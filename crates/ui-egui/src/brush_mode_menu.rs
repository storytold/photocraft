//! The canvas Shift+right-click menu of the painting tools, as in the reference application: Edit
//! Brush… (the Brush Preset picker a plain right-click opens) and the tool's own Mode list from
//! its options bar (blend modes, the Eraser's Brush / Pencil / Block, the Dodge and Burn Range,
//! the Sponge's mode). Every row sets exactly what the tool's options-bar control sets, through
//! the same command (`tools.setBrush` for a brush-based tool's mode) or tool option.

use craft::keymap::Mods;
use craft::ui::contract::Entry; // PLAN: assumed path of the framework `Entry`
use photocraft_doc::{BlendMode, Document, Fill, Layer, LayerContent};
use serde_json::{Value, json};

use crate::canvas_tool_menu::MenuKind;
use crate::{PhotocraftApp, state::Tool};

/// One row of the menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Item {
    /// Opens the Brush Preset picker at the click point.
    EditBrush,
    Separator,
    /// The tool's blend mode.
    Blend(BlendMode),
    /// The Healing Brush's Replace row (#12101): copy the source without healing. It is not a
    /// blend mode: the stroke sends it as a mode word, and the keys and the ⇧+ / ⇧− cycle skip it.
    HealingReplace,
    /// Painting-only: paint behind the layer's pixels (Brush, Pencil and Pattern Stamp).
    Behind,
    /// Painting-only: paint transparency (Brush, Pencil, Paint Bucket).
    Clear,
    /// The Eraser's Mode: `brush`, `pencil` or `block`.
    Eraser(&'static str),
    /// The Dodge and Burn Range: `shadows`, `midtones` or `highlights`.
    Range(&'static str),
    /// The Sponge's mode: `desaturate` or `saturate`.
    Sponge(&'static str),
}

impl Item {
    /// The English label (translated when drawn); `None` for a separator.
    pub(crate) fn label(self) -> Option<&'static str> {
        Some(match self {
            Item::EditBrush => "Edit Brush…",
            Item::Separator => return None,
            Item::Blend(m) => m.label(),
            Item::HealingReplace => "Replace",
            Item::Behind => "Behind",
            Item::Clear => "Clear",
            Item::Eraser(m) => match m {
                "pencil" => "Pencil",
                "block" => "Block",
                _ => "Brush",
            },
            Item::Range(r) => match r {
                "shadows" => "Shadows",
                "highlights" => "Highlights",
                _ => "Midtones",
            },
            Item::Sponge(m) => match m {
                "saturate" => "Saturate",
                _ => "Desaturate",
            },
        })
    }
}

/// The Brush's and Pencil's Mode list in the options bar's order, Behind and Clear after Dissolve:
/// `(mode, behind)`, `(None, false)` being Clear.
pub(crate) fn choices() -> Vec<((Option<BlendMode>, bool), &'static str)> {
    let mut choices: Vec<_> = BlendMode::LAYER_MODES.iter().map(|m| ((Some(*m), false), m.label())).collect();
    let at = choices.iter().position(|o| o.0 == (Some(BlendMode::Dissolve), false)).map_or(choices.len(), |i| i + 1);
    choices.insert(at, ((None, true), "Behind"));
    choices.insert(at + 1, ((None, false), "Clear"));
    choices
}

/// The Pattern and Clone Stamps' Mode list in the options bar's order: [`choices`] without Clear,
/// which the reference application's list doesn't have (#12879, #12602).
pub(crate) fn stamp_choices() -> Vec<((Option<BlendMode>, bool), &'static str)> {
    choices().into_iter().filter(|c| c.0 != (None, false)).collect()
}

/// The blend modes in their menu groups (a separator before Darken, Lighten, Overlay, Difference
/// and Hue), with Behind and/or Clear after Dissolve.
fn blend_items(behind: bool, clear: bool) -> Vec<Item> {
    let mut out = Vec::new();
    for m in BlendMode::LAYER_MODES {
        if crate::panels::blend_shortcut(m).is_some_and(craft::ui::patterns::blend_keys::BlendShortcut::starts_group) {
            out.push(Item::Separator);
        }
        out.push(Item::Blend(m));
        if m == BlendMode::Dissolve {
            if behind {
                out.push(Item::Behind);
            }
            if clear {
                out.push(Item::Clear);
            }
        }
    }
    out
}

/// `tool`'s menu, top to bottom. Empty for a tool without one (its Shift+right-click keeps its
/// other route). Only what the tool's options bar offers is listed: the reference application's
/// Behind for the Paint Bucket, the Blur, Sharpen and Smudge modes, the Spot Healing modes and
/// the Healing Brush's source have no setting here. The Gradient's list has no Behind either;
/// `context_items` adds it on ordinary RGB 8-bit layers.
pub(crate) fn items(tool: Tool) -> Vec<Item> {
    let with_brush = |rest: Vec<Item>| std::iter::once(Item::EditBrush).chain(std::iter::once(Item::Separator)).chain(rest).collect::<Vec<_>>();
    match tool {
        Tool::Brush | Tool::Pencil => with_brush(blend_items(true, true)),
        // The History Brush's measured list has Behind after Dissolve and no Clear (#12849).
        Tool::PatternStamp | Tool::CloneStamp | Tool::HistoryBrush => with_brush(blend_items(true, false)),
        Tool::MixerBrush | Tool::ColorReplacement | Tool::BackgroundEraser | Tool::Blur | Tool::Sharpen | Tool::Smudge => vec![Item::EditBrush],
        Tool::Eraser => ["brush", "pencil", "block"].into_iter().map(Item::Eraser).collect(),
        Tool::Dodge | Tool::Burn => with_brush(["shadows", "midtones", "highlights"].into_iter().map(Item::Range).collect()),
        Tool::Sponge => with_brush(["desaturate", "saturate"].into_iter().map(Item::Sponge).collect()),
        // The measured list (#12101): Replace after Normal, rules before Multiply and before Color.
        Tool::Healing => {
            use BlendMode::*;
            vec![
                Item::Blend(Normal),
                Item::HealingReplace,
                Item::Separator,
                Item::Blend(Multiply),
                Item::Blend(Screen),
                Item::Blend(Darken),
                Item::Blend(Lighten),
                Item::Separator,
                Item::Blend(Color),
                Item::Blend(Luminosity),
            ]
        }
        Tool::Gradient => blend_items(false, false),
        Tool::PaintBucket => blend_items(false, true),
        _ => Vec::new(),
    }
}

/// The context menu offers Behind separately from the Gradient's existing blend shortcuts.
fn context_items(tool: Tool, gradient_pixels: bool) -> Vec<Item> {
    if tool == Tool::Gradient && gradient_pixels { blend_items(true, false) } else { items(tool) }
}

/// The rows' labels for the active target, separators left out (what `ui.inspect` reports as `choices`).
pub(crate) fn labels(app: &PhotocraftApp, tool: Tool) -> Vec<&'static str> {
    context_items(tool, gradient_context_layer(app, tool).is_some()).into_iter().filter_map(|i| shown_label(app, i)).collect()
}

/// Whether this Brush target uses the single-channel layer-mask mode list.
pub(crate) fn limits_layer_mask_modes(app: &PhotocraftApp, tool: Tool) -> bool {
    tool == Tool::Brush && app.layer_mask_targeted()
}

/// Whether the Brush paints on the inks of a Multichannel document or on a spot channel of an RGB
/// one (#28471), which take the modes a layer mask takes. Spot channels in other colour modes and
/// other tools were not measured.
fn brush_on_ink(app: &PhotocraftApp) -> bool {
    use photocraft_engine::channel_cmds::ChannelTarget;
    let Some(st) = app.session.active().filter(|st| app.ui.tool == Tool::Brush && st.doc.quick_mask.is_none()) else { return false };
    let spot = matches!(st.channel_view.target, ChannelTarget::Alpha(i) if st.doc.channels.get(i).is_some_and(|channel| channel.spot.is_some()));
    match st.doc.mode {
        photocraft_color::ColorMode::Multichannel => !crate::panels::color::alpha_target(app),
        photocraft_color::ColorMode::Rgb => spot,
        _ => false,
    }
}

/// The modes a layer mask cannot take because they require transparency or colour.
pub(crate) fn allowed_on_layer_mask(item: Item) -> bool {
    !matches!(
        item,
        Item::Behind
            | Item::Clear
            | Item::Blend(BlendMode::DarkerColor | BlendMode::LighterColor | BlendMode::Hue | BlendMode::Saturation | BlendMode::Color | BlendMode::Luminosity)
    )
}

/// Is a row available? A Brush on a layer mask loses the modes that need colour or transparency. Behind and Clear
/// need transparency: greyed on the Background layer. The Brush's and Pencil's modes also follow the document
/// ([`painting_enabled`]). The Classic gradient also greys Behind on Lock All, locked transparent/image pixels, and a
/// solid colour fill (#18633).
pub(crate) fn enabled(app: &PhotocraftApp, item: Item) -> bool {
    if app.ui.tool == Tool::HistoryBrush
        && let Some(st) = app.session.active()
    {
        let greyed = photocraft_engine::retouch_cmds::history_brush_greyed_modes(st.doc.mode);
        // Behind is greyed with the restricted Indexed and Bitmap lists, as the options bar's.
        if matches!(item, Item::Blend(mode) if greyed.contains(&mode)) || (item == Item::Behind && !greyed.is_empty()) {
            return false;
        }
    }
    if !allowed_on_layer_mask(item) && limits_layer_mask_modes(app, app.ui.tool) {
        return false;
    }
    // The Classic gradient's Indexed Color list keeps only Threshold (Normal) and Dissolve (#17537): the blend keys skip the rest.
    // Gradient mode keeps its keys.
    if app.ui.tool == Tool::Gradient
        && app.ui.tool_options.gradient_classic
        && let Item::Blend(mode) = item
        && !matches!(mode, BlendMode::Normal | BlendMode::Dissolve)
        && app.session.active().is_some_and(|st| st.doc.mode == photocraft_doc::ColorMode::Indexed)
    {
        return false;
    }
    let painting = matches!(app.ui.tool, Tool::Brush | Tool::Pencil);
    match item {
        Item::Separator => false,
        Item::Behind if app.ui.tool == Tool::Gradient => gradient_behind_enabled(app),
        Item::Behind | Item::Clear | Item::Blend(_) if painting => painting_enabled(app, item),
        Item::Behind | Item::Clear => !on_background(app),
        _ => true,
    }
}

/// The Gradient context rules were measured on ordinary RGB8 layer pixels.
fn gradient_context_layer(app: &PhotocraftApp, tool: Tool) -> Option<(&Document, &Layer)> {
    use photocraft_color::{ColorMode, SampleType};

    if tool != Tool::Gradient {
        return None;
    }
    let st = app.session.active()?;
    let doc = st.doc.as_ref();
    if doc.mode != ColorMode::Rgb
        || doc.depth != SampleType::U8
        || doc.has_artboards()
        || app.vector_mask_targeted()
        || crate::canvas::paint_target(app) != json!("pixels")
    {
        return None;
    }
    Some((doc, doc.layer(st.active_layer?)?))
}

/// Whether the Classic gradient's Behind mode can paint into the active layer's transparent areas.
pub(crate) fn gradient_behind_enabled(app: &PhotocraftApp) -> bool {
    let Some(st) = app.session.active() else {
        return true;
    };
    let Some(id) = st.active_layer else {
        return true;
    };
    let Some(l) = st.doc.layer(id) else {
        return true;
    };
    if crate::doc_props_ui::is_background(&st.doc, l) {
        return false;
    }
    // A lock on an enclosing group counts too, as in the canvas menu's rule (`context_enabled`).
    let locks = st.doc.effective_locks(id);
    if locks.all || locks.transparency || locks.pixels {
        return false;
    }
    !matches!(l.content, photocraft_doc::LayerContent::Fill(photocraft_doc::Fill::Solid(_)))
}

fn context_enabled(app: &PhotocraftApp, item: Item) -> bool {
    if app.ui.tool != Tool::Gradient || item != Item::Behind {
        return enabled(app, item);
    }
    let Some((doc, layer)) = gradient_context_layer(app, app.ui.tool) else { return false };
    let locks = doc.effective_locks(layer.id);
    !locks.all && !locks.transparency && !locks.pixels && !doc.is_background(layer.id) && !matches!(layer.content, LayerContent::Fill(Fill::Solid(_)))
}

fn on_background(app: &PhotocraftApp) -> bool {
    app.session.active().is_some_and(|st| st.active_layer.and_then(|id| st.doc.layer(id)).is_some_and(|l| crate::doc_props_ui::is_background(&st.doc, l)))
}

/// The modes a 32-bit RGB document can't paint with (#11815, measured in the reference).
const NOT_IN_RGB32: [BlendMode; 12] = [
    BlendMode::ColorBurn,
    BlendMode::LinearBurn,
    BlendMode::Screen,
    BlendMode::ColorDodge,
    BlendMode::Overlay,
    BlendMode::SoftLight,
    BlendMode::HardLight,
    BlendMode::VividLight,
    BlendMode::LinearLight,
    BlendMode::PinLight,
    BlendMode::HardMix,
    BlendMode::Exclusion,
];

/// Can the Brush or Pencil paint in this Mode row on the active layer and document (#11815)?
/// On a layer's own pixels the Pencil keeps Behind and Clear in 32-bit RGB too (#28568).
/// Behind and Clear need an open document with transparency (not the Background). Indexed documents paint only in
/// Threshold (the Normal row) and Dissolve, Bitmap ones also in Darken and Lighten, and 32-bit
/// RGB loses Behind, Clear and the [`NOT_IN_RGB32`] modes. Other documents keep every row, except what the Pencil
/// loses in Grayscale and Lab, on masks, on alpha channels and on the measured colour-channel targets
/// ([`pencil_target_greys`]).
pub(crate) fn painting_enabled(app: &PhotocraftApp, item: Item) -> bool {
    document_enabled(app, item) && !(app.ui.tool == Tool::Pencil && pencil_target_greys(app, item))
}

/// The modes the Pencil loses in Lab, on the layer's pixels (#28570) and with a + b targeted (#28559), measured in the
/// reference application.
const NOT_IN_LAB: [BlendMode; 8] = [
    BlendMode::Darken,
    BlendMode::ColorBurn,
    BlendMode::Lighten,
    BlendMode::ColorDodge,
    BlendMode::Difference,
    BlendMode::Exclusion,
    BlendMode::Subtract,
    BlendMode::Divide,
];

/// Does the target the stroke paints (the layer's pixels, a layer mask, an alpha channel, Quick Mask or some of the
/// colour channels) take this row from the Pencil's list (#28559, #28570)? Behind and Clear on the layer's pixels are
/// [`document_enabled`]'s. Only the combinations measured in the reference application count; the others, a
/// filter mask among them, keep the document's list.
fn pencil_target_greys(app: &PhotocraftApp, item: Item) -> bool {
    use photocraft_color::{ColorMode, SampleType};
    let Some(st) = app.session.active() else { return false };
    // Colour rows stay selected while the stroke goes to a mask, so they count only when it paints them.
    let target = crate::canvas::paint_target(app);
    let mask = target == json!("mask");
    let pixels = target == json!("pixels");
    if pixels && !matches!(item, Item::Blend(_)) {
        return false;
    }
    let alpha = crate::panels::color::alpha_target(app);
    let colors = st.channel_view.color_selection(photocraft_engine::channel_cmds::color_count(&st.doc)).filter(|_| target.get("colors").is_some());
    let count = colors.map_or(0, |c| c.len());
    let lab_ab = colors.is_some_and(|c| c.indices().eq([1, 2]));
    let (limited, also): (bool, &[BlendMode]) = match (st.doc.mode, st.doc.depth) {
        (ColorMode::Rgb, SampleType::U8) => (mask || count > 0 || alpha || target == json!("quickMask"), &[]),
        (ColorMode::Cmyk, SampleType::U8) => (mask || count == 2, &[]),
        (ColorMode::Lab, SampleType::U8) if pixels => (false, &NOT_IN_LAB),
        (ColorMode::Lab, SampleType::U8) if lab_ab => (true, &NOT_IN_LAB),
        (ColorMode::Lab, SampleType::U8) => (mask || colors.is_some_and(|c| c.indices().eq([0])), &[]),
        (ColorMode::Rgb, SampleType::F32) if mask || count == 2 || alpha => (true, &NOT_IN_RGB32),
        (ColorMode::Grayscale, SampleType::U8) => (pixels, &[]),
        (ColorMode::Grayscale, SampleType::F32) if mask || pixels => (true, &NOT_IN_RGB32),
        _ => (false, &[]),
    };
    (limited && !allowed_on_layer_mask(item)) || matches!(item, Item::Blend(m) if also.contains(&m))
}

/// [`painting_enabled`] without the Pencil's rule for its target.
fn document_enabled(app: &PhotocraftApp, item: Item) -> bool {
    use photocraft_color::{ColorMode, SampleType};
    let Some(st) = app.session.active() else { return !matches!(item, Item::Behind | Item::Clear) };
    if !allowed_on_layer_mask(item) && brush_on_ink(app) {
        return false;
    }
    if app.ui.tool == Tool::Brush && matches!(item, Item::Behind | Item::Clear) && shows_normal(app, Tool::Brush) {
        return false;
    }
    let (mode, depth) = (st.doc.mode, st.doc.depth);
    let blend = match item {
        Item::Blend(m) => Some(m),
        Item::Behind | Item::Clear => None,
        _ => return true,
    };
    if blend.is_none()
        && app.ui.tool == Tool::Pencil
        && (app.layer_mask_targeted()
            || crate::canvas::paint_target(app) == json!("mask")
            || st.active_layer.is_some_and(|id| st.doc.effective_locks(id).transparency))
    {
        return false;
    }
    match (mode, blend) {
        (ColorMode::Indexed, b) => matches!(b, Some(BlendMode::Normal | BlendMode::Dissolve)),
        (ColorMode::Bitmap, b) => matches!(b, Some(BlendMode::Normal | BlendMode::Dissolve | BlendMode::Darken | BlendMode::Lighten)),
        (ColorMode::Rgb, Some(m)) if depth == SampleType::F32 => !NOT_IN_RGB32.contains(&m),
        // Measured for the Pencil on a layer's pixels; the Brush and single channels are not.
        (ColorMode::Rgb, None) if depth == SampleType::F32 && (app.ui.tool != Tool::Pencil || crate::canvas::paint_target(app) != json!("pixels")) => false,
        (_, None) => !on_background(app),
        _ => true,
    }
}

/// Whether a selected Pencil Behind or Clear mode reads Normal on this target.
/// Quick Mask and alpha channels do, also where their menu entries were not measured and stay enabled. The
/// measured colour-channel targets grey both rows, but a stored Behind or Clear still paints there, so the bar keeps
/// naming it (#28559).
pub(crate) fn pencil_shows_normal(app: &PhotocraftApp) -> bool {
    !document_enabled(app, Item::Behind) || app.session.active().is_some_and(|st| st.doc.quick_mask.is_some()) || crate::panels::color::alpha_target(app)
}

/// Whether a Behind or Clear chosen for `tool` reads and paints as Normal on this target, and stays stored for the next
/// one: the Pencil's targets ([`pencil_shows_normal`]), and an alpha channel for the Brush (#27015). The Brush's other
/// targets without transparency were not measured.
pub(crate) fn shows_normal(app: &PhotocraftApp, tool: Tool) -> bool {
    match tool {
        Tool::Brush => crate::panels::color::alpha_target(app),
        Tool::Pencil => pencil_shows_normal(app),
        _ => false,
    }
}

/// Leaving the Pencil on a target measured to refuse Behind and Clear commits the shown Normal (#28572): an Indexed
/// or Bitmap document, Quick Mask or an alpha channel. The Background, a layer mask and locked transparency are not
/// measured and keep the stored mode. `leaving` is the tool given up, whatever `ui.tool` is by now.
pub(crate) fn commit_pencil_mode(app: &mut PhotocraftApp, leaving: Tool) {
    if leaving_commits_normal(app, leaving) {
        set_pencil_normal(app);
    }
}

/// Whether giving up `leaving` on the current target commits Normal ([`commit_pencil_mode`]). A tool letter asks at its
/// press and commits once its tap stands.
pub(crate) fn leaving_commits_normal(app: &PhotocraftApp, leaving: Tool) -> bool {
    leaving == Tool::Pencil
        && app.session.active().is_some_and(|st| {
            matches!(st.doc.mode, photocraft_color::ColorMode::Indexed | photocraft_color::ColorMode::Bitmap)
                || st.doc.quick_mask.is_some()
                || crate::panels::color::alpha_target(app)
        })
}

/// The Pencil `leaving` for `entering` on a switch that stands. `recorded`: a held letter's press already found the
/// Pencil given up on a target that refuses the mode ([`crate::spring_tools::Spring::commits_pencil_normal`]); that
/// decision stands whatever the target is by now. Otherwise the current target decides ([`commit_pencil_mode`]).
pub(crate) fn commit_pencil_switch(app: &mut PhotocraftApp, leaving: Tool, entering: Tool, recorded: bool) {
    if entering == Tool::Pencil {
        return;
    }
    if recorded {
        set_pencil_normal(app);
    } else if leaving != entering {
        commit_pencil_mode(app, leaving);
    }
}

/// Whether the Pencil has a Behind or Clear stored (the brush [`set_pencil_normal`] would turn to Normal).
pub(crate) fn pencil_has_stored_mode(app: &PhotocraftApp) -> bool {
    let brush = if app.ui.brush_tool == Tool::Pencil {
        Some(&*app.session.tools.brush)
    } else {
        app.ui.tool_brushes.iter().find(|(tool, _)| *tool == Tool::Pencil).map(|(_, brush)| brush)
    };
    app.ui.tool_options.pencil_clear || brush.is_some_and(|brush| brush.behind)
}

/// Turns a stored Pencil Behind or Clear into Normal; any other mode stays. The Pencil's brush is the session brush
/// or, once another brush tool took that over, its own saved one.
pub(crate) fn set_pencil_normal(app: &mut PhotocraftApp) {
    let clear = std::mem::take(&mut app.ui.tool_options.pencil_clear);
    let session_brush = app.ui.brush_tool == Tool::Pencil;
    let brush = if session_brush {
        Some(&mut *app.session.tools.brush)
    } else {
        app.ui.tool_brushes.iter_mut().find(|(tool, _)| *tool == Tool::Pencil).map(|(_, brush)| brush)
    };
    let mut changed = false;
    if let Some(brush) = brush
        && (clear || brush.behind)
    {
        brush.behind = false;
        brush.mode = BlendMode::Normal;
        changed = true;
    }
    // The session brush is saved as the last brush by its revision; the Pencil's own copy is compared by value.
    if changed && session_brush {
        app.session.tools.brush_changed();
    }
}

/// [`painting_enabled`] for an options-bar Mode choice: `(mode, behind)`, `(None, false)` Clear.
pub(crate) fn choice_enabled(app: &PhotocraftApp, choice: (Option<BlendMode>, bool)) -> bool {
    painting_enabled(
        app,
        match choice {
            (Some(m), _) => Item::Blend(m),
            (None, true) => Item::Behind,
            (None, false) => Item::Clear,
        },
    )
}

/// The Brush's or Pencil's options-bar Mode list for the active document, worked out before the
/// dropdown borrows the tool options: the choices it greys, and whether Normal reads Threshold.
pub(crate) struct PaintModes {
    pub(crate) disabled: Vec<(Option<BlendMode>, bool)>,
    pub(crate) threshold: bool,
}

impl PaintModes {
    pub(crate) fn of(app: &PhotocraftApp) -> Self {
        let disabled = choices().into_iter().map(|(c, _)| c).filter(|c| !choice_enabled(app, *c)).collect();
        Self { disabled, threshold: threshold_label(app) }
    }
}

/// Indexed and Bitmap documents call the first painting mode Threshold, not Normal (#11815).
pub(crate) fn threshold_label(app: &PhotocraftApp) -> bool {
    app.session.active().is_some_and(|st| matches!(st.doc.mode, photocraft_color::ColorMode::Indexed | photocraft_color::ColorMode::Bitmap))
}

/// A row's label as the menu shows it: Normal reads Threshold for the Brush and Pencil in an
/// Indexed or Bitmap document.
pub(crate) fn shown_label(app: &PhotocraftApp, item: Item) -> Option<&'static str> {
    if item == Item::Blend(BlendMode::Normal) && matches!(app.ui.tool, Tool::Brush | Tool::Pencil) && threshold_label(app) {
        return Some("Threshold");
    }
    item.label()
}

/// The checked row: `tool`'s current mode, as its options bar shows it.
pub(crate) fn current(app: &PhotocraftApp, tool: Tool) -> Option<Item> {
    let item = stored(app, tool)?;
    if matches!(item, Item::Behind | Item::Clear) && shows_normal(app, tool) { Some(Item::Blend(BlendMode::Normal)) } else { Some(item) }
}

/// The chosen mode even if this target displays a different value.
pub(crate) fn stored(app: &PhotocraftApp, tool: Tool) -> Option<Item> {
    let o = &app.ui.tool_options;
    let brush = &app.session.tools.brush;
    let painting = |clear: bool| {
        if clear {
            Item::Clear
        } else if brush.behind {
            Item::Behind
        } else {
            Item::Blend(brush.mode)
        }
    };
    let item = match tool {
        Tool::Brush => painting(o.brush_clear),
        Tool::Pencil => painting(o.pencil_clear),
        Tool::PatternStamp | Tool::CloneStamp | Tool::HistoryBrush => painting(false),
        // Replace wins over the brush's blend mode: it is the row the tool option selects (#12101).
        Tool::Healing => {
            if o.healing_replace {
                Item::HealingReplace
            } else {
                Item::Blend(crate::blend_keys::brush_tool_mode(tool, brush.mode))
            }
        }
        // Outside ordinary RGB 8-bit layers the menu has no Behind row for the Gradient, so no row
        // is checked rather than Normal (#12011). On those layers `context_items` adds Behind and
        // `checked` leaves every row unchecked.
        Tool::Gradient if o.gradient_behind => Item::Behind,
        Tool::Gradient => Item::Blend(o.gradient_blend_mode),
        Tool::PaintBucket if crate::panels::options_bar::fill::bucket_background_normal(app) => Item::Blend(BlendMode::Normal),
        Tool::PaintBucket if o.bucket_clear => Item::Clear,
        // This menu has no Behind row for the bucket yet, so no row is checked rather than Normal.
        Tool::PaintBucket if o.bucket_behind => Item::Behind,
        Tool::PaintBucket => Item::Blend(o.bucket_blend_mode),
        _ => return items(tool).into_iter().find(|i| ui_value(app, *i).is_some_and(|v| v)),
    };
    Some(item)
}

/// Whether a tool-option row (Eraser, Range, Sponge) is the current value; `None` for other rows.
fn ui_value(app: &PhotocraftApp, item: Item) -> Option<bool> {
    let o = &app.ui.tool_options;
    Some(match item {
        Item::Eraser(m) => o.eraser_mode == m,
        Item::Range(r) => o.tone(app.ui.tool).range == r,
        Item::Sponge(m) => o.sponge_mode == m,
        _ => return None,
    })
}

/// Does the active tool have a menu for this gesture (Shift, without Alt, Ctrl or Command)?
pub(crate) fn is_gesture(tool: Tool, mods: Mods) -> bool {
    mods.shift && !mods.alt && !mods.ctrl && !mods.cmd && !items(tool).is_empty()
}

/// Does a right-click with `mods` at document point `doc` open the menu? The Shift gesture for
/// every tool that has one, and a plain right-click with the Eraser in Block mode, where the Brush
/// Preset picker's Size and Hardness mean nothing (#11937), or with the Paint Bucket (#12530), as
/// in the reference application.
/// A plain right-click opens it only where it would otherwise open the picker or nothing: with the
/// Erase preference it still erases, and on the pasteboard its colour menu opens. `doc` is `None`
/// where the press has no document point (the pasteboard check is then the caller's).
pub(crate) fn opens_on(app: &PhotocraftApp, tool: Tool, mods: Mods, doc: Option<[f64; 2]>) -> bool {
    let plain = mods.is_none();
    let block = tool == Tool::Eraser && app.ui.tool_options.eraser_mode == "block";
    let pasteboard = doc.is_some_and(|d| crate::canvas_tool_menu::pasteboard_at(app, tool, d));
    // An open Free Transform box owns the plain right-click: its transform menu opens instead.
    let bucket = tool == Tool::PaintBucket && app.ui.transform.is_none();
    is_gesture(tool, mods) || (plain && (block || bucket) && !crate::paint_mouse::right_erases(app, tool) && !pasteboard)
}

/// The engine command a row runs, if any: a brush-based tool's mode goes through
/// `tools.setBrush`, as its options-bar dropdown does. The Brush, Pencil and both stamps also set
/// or clear Behind (Clear keeps the underlying mode, as the options bar does).
pub(crate) fn engine_call(app: &PhotocraftApp, tool: Tool, item: Item) -> Option<(&'static str, Value)> {
    let brush = match (tool, item) {
        (Tool::Brush | Tool::Pencil | Tool::PatternStamp | Tool::CloneStamp | Tool::HistoryBrush, Item::Blend(m)) => json!({"mode": m, "behind": false}),
        (Tool::Brush | Tool::Pencil | Tool::PatternStamp | Tool::CloneStamp | Tool::HistoryBrush, Item::Behind) => {
            json!({"mode": BlendMode::Normal, "behind": true})
        }
        (Tool::Brush | Tool::Pencil, Item::Clear) => json!({"mode": app.session.tools.brush.mode, "behind": false}),
        (Tool::Healing, Item::Blend(m)) => json!({"mode": m}),
        _ => return None,
    };
    Some(("tools.setBrush", json!({ "brush": brush })))
}

/// The row of the open menu whose English label is `label`, if it can be chosen now. The label is the one the
/// menu shows, so Threshold names the Normal row of the Brush and Pencil in an Indexed or Bitmap document (#13167);
/// Normal still picks it.
pub(crate) fn find(app: &PhotocraftApp, label: &str) -> Result<Item, String> {
    if !app.ui.canvas_tool_menu.as_ref().is_some_and(|m| matches!(m.kind, MenuKind::BrushMode { .. }) && m.tool == app.ui.tool) {
        return Err("no Shift+right-click menu is open".into());
    }
    let tool = app.ui.tool;
    let item = context_items(tool, gradient_context_layer(app, tool).is_some())
        .into_iter()
        .find(|i| shown_label(app, *i) == Some(label) || i.label() == Some(label))
        .ok_or_else(|| format!("the menu has no row `{label}`"))?;
    if !context_enabled(app, item) {
        return Err(format!("`{label}` is unavailable"));
    }
    Ok(item)
}

/// Chooses `item` for the active tool and closes the menu.
pub(crate) fn choose(app: &mut PhotocraftApp, item: Item) {
    let tool = app.ui.tool;
    let pos = app.ui.canvas_tool_menu.take().filter(|m| matches!(m.kind, MenuKind::BrushMode { .. })).map(|m| m.pos);
    if !context_enabled(app, item) {
        return;
    }
    // Normal is already shown on this Background. Picking it keeps Clear/Behind for the next layer.
    if tool == Tool::PaintBucket && item == Item::Blend(BlendMode::Normal) && crate::panels::options_bar::fill::bucket_background_normal(app) {
        return;
    }
    crate::paint_mouse::sync_tool_brush(app);
    if let Some((id, params)) = engine_call(app, tool, item) {
        match app.run(id, params) {
            Ok(_) => match tool {
                Tool::Brush => app.ui.tool_options.brush_clear = item == Item::Clear,
                Tool::Pencil => app.ui.tool_options.pencil_clear = item == Item::Clear,
                // Any of the seven blend modes leaves Replace (#12101).
                Tool::Healing => app.ui.tool_options.healing_replace = false,
                _ => {}
            },
            Err(e) => app.ui.status = e,
        }
        return;
    }
    match item {
        Item::EditBrush => {
            if let Some(at) = pos {
                crate::brush_picker::open(app, at);
            }
        }
        Item::Eraser(m) => crate::canvas::strokes::set_eraser_mode(app, m),
        Item::Range(r) if tool == Tool::Burn => app.ui.tool_options.burn.range = r.into(),
        Item::Range(r) => app.ui.tool_options.dodge.range = r.into(),
        Item::Sponge(m) => app.ui.tool_options.sponge_mode = m.into(),
        // Replace is a tool option: it runs no command and adds no History step (#12101).
        Item::HealingReplace if tool == Tool::Healing => app.ui.tool_options.healing_replace = true,
        Item::Blend(m) if tool == Tool::Gradient => crate::blend_keys::set_gradient_mode(app, m),
        Item::Behind if tool == Tool::Gradient => {
            app.ui.tool_options.gradient_behind = true;
            app.ui.tool_options.gradient_blend_mode = BlendMode::Normal;
        }
        Item::Blend(m) if tool == Tool::PaintBucket => {
            app.ui.tool_options.bucket_clear = false;
            app.ui.tool_options.bucket_behind = false;
            app.ui.tool_options.bucket_blend_mode = m;
        }
        Item::Clear if tool == Tool::PaintBucket => {
            app.ui.tool_options.bucket_clear = true;
            app.ui.tool_options.bucket_behind = false;
        }
        _ => {}
    }
}

/// The row drawn checked. The Paint Bucket's plain right-click menu and the Gradient's
/// ordinary RGB context menu check none. `plain` identifies the plain right-click route.
pub(crate) fn checked(app: &PhotocraftApp, tool: Tool, plain: bool) -> Option<Item> {
    if (plain && tool == Tool::PaintBucket) || gradient_context_layer(app, tool).is_some() { None } else { current(app, tool) }
}

/// `tool`'s menu rows for the framework menu: the English label is the row id (what
/// `ui.context.choose` sends), the checked row is [`checked`], and Behind and Clear are greyed
/// on the Background. The tool's own brush is synced when the menu opens.
pub(crate) fn entries(app: &PhotocraftApp, tool: Tool, plain: bool) -> Vec<Entry<String>> {
    let current = checked(app, tool, plain);
    context_items(tool, gradient_context_layer(app, tool).is_some())
        .into_iter()
        .map(|item| match item.label() {
            Some(label) => {
                // The id is the English label as shown, so `ui.context.choose` takes what the menu reads: the
                // Brush and Pencil show Normal as Threshold in an Indexed or Bitmap document (#11815, #13167).
                let shown = shown_label(app, item).unwrap_or(label);
                Entry::new(shown.to_string(), tl!(shown).to_string()).enabled(context_enabled(app, item)).checked(Some(item) == current)
            }
            None => Entry::separator(),
        })
        .collect()
}

#[cfg(test)]
#[path = "pencil_stored_mode_tool_switch_tests.rs"]
mod pencil_stored_mode_tool_switch_tests;

#[cfg(test)]
#[path = "eraser_block_right_click_tests.rs"]
mod eraser_block_right_click_tests;

#[cfg(test)]
#[path = "gradient_shift_mode_list_tests.rs"]
mod gradient_shift_mode_list_tests;

#[cfg(test)]
#[path = "pattern_stamp_behind_tests.rs"]
mod pattern_stamp_behind_tests;

#[cfg(test)]
#[path = "clone_stamp_behind_tests.rs"]
mod clone_stamp_behind_tests;

#[cfg(test)]
#[path = "paint_bucket_right_click_menu_tests.rs"]
mod paint_bucket_right_click_menu_tests;

#[cfg(test)]
#[path = "brush_mode_alpha_channel_tests.rs"]
mod brush_mode_alpha_channel_tests;

#[cfg(test)]
#[path = "brush_mode_ink_target_tests.rs"]
mod brush_mode_ink_target_tests;

#[cfg(test)]
#[path = "brush_mode_no_document_tests.rs"]
mod brush_mode_no_document_tests;

#[cfg(test)]
#[path = "history_brush_behind_menu_tests.rs"]
mod history_brush_behind_menu_tests;
