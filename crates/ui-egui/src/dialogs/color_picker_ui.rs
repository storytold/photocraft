//! Photoshop's Color Picker (Foreground / Background Color) on the framework's `ColorPickerDialog`.
//!
//! Every opener builds the dialog, opens it on the dialog host and records what it is for in
//! `app.color_targets` ([`PickTarget`]). [`take`] runs once per pass from `dialogs::TAKERS`: it
//! serves the dialog's Add to Swatches and canvas eyedropper, previews the picked
//! colour in its parent ([`live_preview`]) and commits an OK to the target ([`commit`]). A hosted
//! dialog's colour row opens a child with [`open_for_request`] and pulls the answer with
//! [`answer_for`]; a window the app holds itself opens one with [`open_for_window`] and pulls the
//! answer with [`answer_for_window`].

use craft::cms::convert::CmykConverter;
use craft::color_ui::CmykModel;
use craft::color_ui::ui::{ColorPickerDialog, ColorPickerResult, PickedColor};
use craft::theme::{FloatRgbModel, ModelValues, Srgba};
use craft::ui::dialog::{DialogId, DialogResult, StackDialog};
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog};
use craft::ui::runtime::memory::SaveKey;
use craft::ui::runtime::requests::ColorRequest;
use photocraft_doc::{DocId, Document, LayerId, SampleType};
use photocraft_engine::RoleModel;
use photocraft_engine::color_cmds::ColorExt;
use photocraft_engine::preset_store::{Asset, PresetStoreExt as _};
use photocraft_engine::presets::swatches::{SwatchColor, SwatchConv};
use serde_json::{Value, json};
use std::hash::Hash;

use crate::PhotocraftApp;
use crate::dialogs::{
    channel_options_ui,
    filter_dialog::rows::{INDEXED_COLOR, MATTE, MATTE_COLOR},
    params,
};
use crate::shape_fill_ui::{GradientStopTarget, ShapeTarget};

/// RGB precision of the target captured when a picker opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PickerDomain {
    Legacy,
    Float32,
    BoundedFloat32,
}

impl PickerDomain {
    pub(crate) fn for_document(doc: &Document) -> Self {
        if doc.depth == SampleType::F32 { Self::Float32 } else { Self::Legacy }
    }

    pub(crate) fn configure(self, dialog: ColorPickerDialog) -> ColorPickerDialog {
        match self {
            Self::Legacy => dialog,
            Self::Float32 => dialog.working_rgb(FloatRgbModel::raw()),
            Self::BoundedFloat32 => dialog.working_rgb(FloatRgbModel::bounded()),
        }
    }

    pub(crate) fn same_rgb(self, a: Srgba, b: Srgba) -> bool {
        match self {
            Self::Legacy => a.same_rgb8(b),
            Self::Float32 => a.to_rgb_array() == b.to_rgb_array(),
            Self::BoundedFloat32 => bounded_rgb(a) == bounded_rgb(b),
        }
    }

    pub(crate) fn color_value(self, color: Srgba) -> Value {
        match self {
            Self::Legacy => json!(rgb_hex(color)),
            Self::Float32 => json!(color.to_rgb_array()),
            Self::BoundedFloat32 => json!(bounded_rgb(color)),
        }
    }

    pub(crate) fn for_form(held: &Value) -> Self {
        if held["exactRgb"].as_bool() == Some(true) { Self::Float32 } else { Self::Legacy }
    }

    fn for_command(self, command: &str) -> Self {
        if self == Self::Legacy {
            return Self::Legacy;
        }
        match command {
            photocraft_engine::gradient_fill_cmds::STOP => Self::BoundedFloat32,
            "type.setStyle" | "layer.fill.solidColor.set" | "layer.newFillLayer.solidColor" | "shape.edit" | "layer.artboard.set" | "count.setGroup" => {
                Self::Float32
            }
            _ => Self::Legacy,
        }
    }
}

fn bounded_rgb(color: Srgba) -> [f32; 3] {
    color.to_rgb_array().map(|channel| channel.clamp(0.0, 1.0))
}

/// What a picker's OK sets.
#[derive(Clone, Debug)]
pub(crate) enum PickTarget {
    /// The foreground colour.
    Foreground,
    /// The background colour.
    Background,
    /// Runs `command` with `params` plus `"color"`; `document` is the document the picker opened on.
    Command {
        command: String,
        params: Value,
        document: Option<DocId>,
        domain: PickerDomain,
    },
    /// A shape layer's fill or stroke, or the next shape's colours.
    Shape(ShapeTarget),
    /// A single colour stop in a shape layer's gradient fill or stroke.
    ShapeGradientStop(GradientStopTarget),
    /// The colour of a Solid Color fill layer.
    SolidFill {
        document: DocId,
        layer: LayerId,
        domain: PickerDomain,
    },
    /// A Solid Color fill layer created on OK.
    NewSolidFill {
        document: DocId,
        domain: PickerDomain,
    },
    FillBehind {
        document: DocId,
        layer: LayerId,
        domain: PickerDomain,
    },
    /// A colour row `key` of the hosted dialog `parent`; the answer waits in [`answer_for`].
    Request {
        parent: DialogId,
        key: String,
        domain: PickerDomain,
        /// The previous Matte when choosing Custom… opened the picker, possibly absent from the fields.
        matte_before: Option<Option<FieldValue>>,
    },
    /// The Crop shield's custom colour.
    CropShield,
    /// The Artboard tool's custom background.
    ArtboardBackground,
    /// The Frame tool's stroke color for new frames.
    FrameToolStroke,
    /// The stroke colour of frame `layer` in `document` (Properties).
    FrameStroke {
        document: DocId,
        layer: LayerId,
    },
    /// The Note tool's colour for new notes.
    NoteColor,
    /// The pasteboard's custom colour.
    Pasteboard,
    /// The colour `item` of `library` in the Libraries panel (#31325): OK changes it there and makes it the foreground colour.
    LibraryColor {
        library: String,
        item: String,
    },
    /// The Remove tool's overlay colour (#12549).
    RemoveOverlayColor,
    /// The Path Options gear's colour (the Pen's, Path Selection's, Direct Selection's and Ellipse's): the line the path overlay draws (#25230).
    PathOptionsColor,
    /// A colour row `key` of `window`, which the app holds itself; the answer waits in [`answer_for_window`].
    Window {
        window: PickWindow,
        key: String,
    },
    /// A colour that applies to nothing, as a Type Mask edit's text colour: OK closes the picker and changes nothing (#12081).
    Inapplicable,
}

/// The windows the app holds itself (no parent dialog) that open a Color Picker for a colour of theirs. Each one's
/// picker and answers are its own: one window closing never takes another's picker.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PickWindow {
    /// The Preferences window's colour rows.
    Preferences,
    /// The Properties panel's colour wells (an adjustment layer's colours).
    Properties,
}

impl PickWindow {
    /// The id under which this window's answers wait in `app.color_answers`.
    fn answers(self) -> DialogId {
        egui::Id::unique(("pc-color-picker-window", self))
    }
}

impl PickTarget {
    /// The dialog key: the result key and the key of an eyedropper answer.
    fn key(&self) -> String {
        match self {
            PickTarget::Foreground => "foreground".into(),
            PickTarget::Background => "background".into(),
            PickTarget::Command { .. } => "command".into(),
            PickTarget::Shape(_) => "shape".into(),
            PickTarget::ShapeGradientStop(_) => "shapeGradientStop".into(),
            PickTarget::SolidFill { .. } => "solidFill".into(),
            PickTarget::NewSolidFill { .. } => "newSolidFill".into(),
            PickTarget::FillBehind { .. } => "fillBehind".into(),
            PickTarget::Request { key, .. } | PickTarget::Window { key, .. } => key.clone(),
            PickTarget::CropShield => "cropShield".into(),
            PickTarget::ArtboardBackground => "artboardBackground".into(),
            PickTarget::FrameToolStroke => "frameToolStroke".into(),
            PickTarget::FrameStroke { .. } => "frameStroke".into(),
            PickTarget::NoteColor => "noteColor".into(),
            PickTarget::Pasteboard => "pasteboard".into(),
            PickTarget::LibraryColor { .. } => "libraryColor".into(),
            PickTarget::RemoveOverlayColor => "removeOverlayColor".into(),
            PickTarget::PathOptionsColor => "pathOptionsColor".into(),
            PickTarget::Inapplicable => "inapplicable".into(),
        }
    }
}

/// What makes two pickers the same target: the kind and its keys, never the command's params or the
/// colour. The host replaces an open picker only for an equal identity.
#[derive(Hash, Debug)]
enum Identity<'a> {
    Plain(&'static str),
    Request(DialogId, &'a str),
    Window(PickWindow, &'a str),
    Command(&'a str, Option<u64>),
    LibraryColor(&'a str, &'a str),
    Shape(bool, Option<u64>),
    ShapeGradientStop(u64, u64, bool, usize),
    SolidFill(u64, u64),
    NewSolidFill(u64),
    FillBehind(u64, u64),
    FrameStroke(u64, u64),
}

impl PickTarget {
    fn identity(&self) -> Identity<'_> {
        match self {
            PickTarget::Foreground => Identity::Plain("foreground"),
            PickTarget::Background => Identity::Plain("background"),
            PickTarget::CropShield => Identity::Plain("cropShield"),
            PickTarget::ArtboardBackground => Identity::Plain("artboardBackground"),
            PickTarget::FrameToolStroke => Identity::Plain("frameToolStroke"),
            PickTarget::NoteColor => Identity::Plain("noteColor"),
            PickTarget::Pasteboard => Identity::Plain("pasteboard"),
            PickTarget::LibraryColor { library, item } => Identity::LibraryColor(library, item),
            PickTarget::RemoveOverlayColor => Identity::Plain("removeOverlayColor"),
            PickTarget::PathOptionsColor => Identity::Plain("pathOptionsColor"),
            PickTarget::Inapplicable => Identity::Plain("inapplicable"),
            PickTarget::Request { parent, key, .. } => Identity::Request(*parent, key),
            PickTarget::Window { window, key } => Identity::Window(*window, key),
            PickTarget::Command { command, document, .. } => Identity::Command(command, document.map(|d| d.0)),
            PickTarget::Shape(t) => Identity::Shape(t.which == crate::shape_fill_ui::Paint::Stroke, t.layer.map(|l| l.0)),
            PickTarget::ShapeGradientStop(t) => Identity::ShapeGradientStop(t.document.0, t.layer.0, t.which == crate::shape_fill_ui::Paint::Stroke, t.index),
            PickTarget::SolidFill { document, layer, .. } => Identity::SolidFill(document.0, layer.0),
            PickTarget::NewSolidFill { document, .. } => Identity::NewSolidFill(document.0),
            PickTarget::FillBehind { document, layer, .. } => Identity::FillBehind(document.0, layer.0),
            PickTarget::FrameStroke { document, layer } => Identity::FrameStroke(document.0, layer.0),
        }
    }
}

/// `"#rrggbb"` of channels in 0..1.
pub fn hex(c: [f32; 3]) -> String {
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", q(c[0]), q(c[1]), q(c[2]))
}

/// Encode a tool swatch for a text command in its destination document.
pub(crate) fn document_color(doc: Option<&Document>, rgba: [f32; 4]) -> Value {
    let domain = doc.map_or(PickerDomain::Legacy, PickerDomain::for_document);
    domain.color_value(Srgba::rgb(rgba[0], rgba[1], rgba[2]))
}

/// The channels of `"#rrggbb"`.
pub fn parse_hex(s: &str) -> Option<[f32; 3]> {
    let h = s.trim().trim_start_matches('#');
    // `from_str_radix` accepts a leading '+', so require plain hex digits first.
    if h.len() != 6 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    // `get`, not `[..]`: typed text may be multi-byte, and a byte range can split a character.
    let c = |i: usize| u8::from_str_radix(h.get(i..i + 2)?, 16).ok().map(|v| f32::from(v) / 255.0);
    Some([c(0)?, c(2)?, c(4)?])
}

/// `"#rrggbb"` of a colour.
pub(crate) fn rgb_hex(c: Srgba) -> String {
    hex(c.to_rgb_array())
}

/// The picker's title for the colour called `name`: "Color Picker (Vine Color)".
pub fn title_for(name: &str) -> String {
    crate::i18n::fmt(tl!("Color Picker ({name})"), &[("name", name)])
}

/// CMYK inks (0..1) as the picker's model values (percent).
pub(crate) fn inks_model(inks: [f32; 4]) -> ModelValues {
    ModelValues::new("cmyk", &inks.map(|v| v * 100.0))
}

/// The CMYK inks (0..1) a picked colour was entered as; `None` when it was not entered in CMYK.
pub(crate) fn inks_of(picked: &PickedColor) -> Option<[f32; 4]> {
    let m = picked.model.as_ref().filter(|m| m.model == "cmyk")?;
    let v = m.values;
    Some([v[0] / 100.0, v[1] / 100.0, v[2] / 100.0, v[3] / 100.0])
}

/// Whether two ink sets are the same after the round trip through percent.
pub(crate) fn same_inks(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-4)
}

pub(crate) fn document_converter(app: &PhotocraftApp) -> Option<CmykConverter> {
    app.session
        .active()
        .filter(|st| st.doc.mode == photocraft_doc::ColorMode::Cmyk)
        .map(|state| CmykConverter::new(app.session.color().document_profile(&state.doc)).unwrap_or_else(|_| CmykConverter::coated().clone()))
}

/// Tool colours use the active CMYK document's profile so the picker's fields and the sampled RGB
/// stand-in describe the same inks. Other targets and modes use the session's working CMYK.
pub(crate) fn converter(app: &PhotocraftApp, target: &PickTarget) -> CmykConverter {
    use craft::theme::ColorModel as _;

    let working = || app.session.color().working_cmyk_converter();
    let (role, [r, g, b, _]) = match target {
        PickTarget::Foreground => (0, app.session.tools.foreground),
        PickTarget::Background => (1, app.session.tools.background),
        _ => return working(),
    };
    let document = document_converter(app);

    // Inks held in the tool swatches open through the profile they were entered in (the picker that stored them
    // recorded it), then the active document's, then the working one; the first that gives back the swatch's RGB.
    if let Some(inks) = app.session.tools.picked_role_cmyk(role) {
        let values = inks_model(inks);
        let rgb = Srgba::rgb(r, g, b);
        let matches = |converter: &CmykConverter| CmykModel::new(converter.clone()).to_srgb(&values.values).same_rgb8(rgb);
        let stored = app.tool_ink_converters.iter().rev().find(|(c, k, _)| *c == [r, g, b] && same_inks(*k, inks)).map(|(.., converter)| converter.clone());
        if let Some(found) = stored.into_iter().chain(document.clone()).chain(std::iter::once_with(working)).find(|converter| matches(converter)) {
            return found;
        }
    }

    document.unwrap_or_else(working)
}

/// The profile new CMYK values convert through: the active CMYK document's, otherwise the working CMYK.
fn active_converter(app: &PhotocraftApp) -> CmykConverter {
    document_converter(app)
        .unwrap_or_else(|| CmykConverter::new(app.session.color().working(photocraft_doc::ColorMode::Cmyk)).unwrap_or_else(|_| CmykConverter::coated().clone()))
}

/// A tool colour's picker opens through the profile its inks were entered in, which serves only to show those inks
/// (#24846). Once the colour is edited, the picker converts through the active profile, and the edited inks are
/// converted again through it; back on the opening colour it returns to the opening profile.
fn follow_active_profile(app: &mut PhotocraftApp, id: DialogId) {
    let Some(target) = app.color_targets.get(&id).filter(|t| matches!(t, PickTarget::Foreground | PickTarget::Background)).cloned() else { return };
    let Some(picker) = app.framework.dialogs.get_by_id::<ColorPickerDialog>(id) else { return };
    // A library swatch keeps its own colour and values.
    if picker.picked_swatch().is_some() {
        return;
    }
    let (Some(current), opening) = (picker.current(), picker.opening()) else { return };
    let unedited = opening == Some(current);
    let wanted = if unedited { converter(app, &target) } else { active_converter(app) };
    if app.tool_picker_converters.get(&id).is_some_and(|used| used.profile().same_bytes(wanted.profile())) {
        return;
    }
    let Some(picker) = app.framework.dialogs.get_mut_by_id::<ColorPickerDialog>(id) else { return };
    // The dialog exposes its converter as a builder. Keep the opening colour, requests and live state.
    let dialog = std::mem::replace(picker, ColorPickerDialog::foreground(current.color));
    *picker = dialog.cmyk(&wanted);
    if !unedited && let Some(values) = current.model.filter(|m| m.model == "cmyk") {
        use craft::theme::ColorModel as _;
        let color = CmykModel::new(wanted.clone()).to_srgb(&values.values).with_alpha(current.color.a);
        picker.set_color(PickedColor::in_model(color, values));
    }
    app.tool_picker_converters.insert(id, wanted);
}

/// The colour OK stores for tool colour `background` (or the foreground) and the profile its inks stay tied to. The
/// swatch's own inks keep the profile they were entered in; new inks convert through the active profile (#24846),
/// also when they reach the picker without an edit pass, as automation's do.
fn settle_inks(app: &PhotocraftApp, background: bool, picked: &PickedColor, profile: Option<CmykConverter>) -> (PickedColor, Option<CmykConverter>) {
    use craft::theme::ColorModel as _;

    let Some(inks) = inks_of(picked) else { return (*picked, profile) };
    let c = if background { app.session.tools.background } else { app.session.tools.foreground };
    let kept = app.session.tools.picked_role_cmyk(usize::from(background)).is_some_and(|held| same_inks(held, inks))
        && picked.color.same_rgb8(Srgba::rgb(c[0], c[1], c[2]));
    let active = active_converter(app);
    if kept || profile.as_ref().is_some_and(|used| used.profile().same_bytes(active.profile())) {
        return (*picked, profile);
    }
    let values = inks_model(inks);
    let color = CmykModel::new(active.clone()).to_srgb(&values.values).with_alpha(picked.color.a);
    (PickedColor::in_model(color, values), Some(active))
}

/// Remembers that the inks of tool colour `target` were entered through the converter its picker used.
fn remember_ink_converter(app: &mut PhotocraftApp, target: &PickTarget, converter: CmykConverter) {
    let color = match target {
        PickTarget::Background => app.session.tools.background,
        _ => app.session.tools.foreground,
    };
    let Some(inks) = app.session.tools.picked_role_cmyk(usize::from(matches!(target, PickTarget::Background))) else { return };
    let rgb = [color[0], color[1], color[2]];
    let profile_id = crate::tool_memory::builtin_cmyk_profile_id(&converter);
    remember_converter(app, rgb, inks, converter);
    // The swatches of Quick Mask and of every ink together are transient and must not authorize a persistent role profile.
    if !app.session.tools.session_pair_shown() {
        let pair = usize::from(app.session.tools.mask_swatches_active());
        let role = usize::from(matches!(target, PickTarget::Background));
        app.prefs_rt.tool_cmyk_profile_write_roles[pair * 2 + role] = Some((rgb, inks, profile_id));
        app.prefs_rt.tool_cmyk_profiles_dirty = true;
    }
}

pub(crate) fn remember_converter(app: &mut PhotocraftApp, rgb: [f32; 3], inks: [f32; 4], converter: CmykConverter) {
    let profile_changed = app
        .tool_ink_converters
        .iter()
        .rev()
        .find(|(c, k, _)| *c == rgb && same_inks(*k, inks))
        .is_none_or(|(_, _, current)| !current.profile().same_bytes(converter.profile()));
    // A swatch (including the pairs put aside by Quick Mask or every ink together, whichever is current) can outlive the recent picks.
    let tools = &app.session.tools;
    let aside = [tools.quick_mask_aside.1, tools.several_aside.1];
    app.tool_ink_converters.retain(|(c, k, _)| {
        (*c != rgb || !same_inks(*k, inks))
            && tools
                .cmyk_roles
                .iter()
                .flatten()
                .chain(aside.iter().flatten())
                .flatten()
                .chain(tools.cmyk_picks.iter())
                .any(|(r, i)| r == c && same_inks(*i, *k))
    });
    app.tool_ink_converters.push((rgb, inks, converter));
    if profile_changed {
        app.prefs_rt.tool_cmyk_profiles_dirty = true;
    }
}

/// Opens `dialog` for `target` with the app's picker features, under `parent` when it has one. No screen eyedropper
/// button: the reference application's picker has none and samples by a click on the canvas (#17017).
fn launch(app: &mut PhotocraftApp, dialog: ColorPickerDialog, parent: Option<DialogId>, target: PickTarget) -> DialogId {
    let profile = converter(app, &target);
    let mut dialog = dialog.cmyk(&profile).canvas_samples(true).eyedropper(false).add_to_swatches(true).instance(target.identity());
    // In a Lab document the picker opens on `L:` (#19716) and keeps the Lab values it shows (#19720).
    if lab_document(app) {
        dialog = dialog.focus_lab_lightness().lab_values_as_shown();
    }
    let domain = match &target {
        PickTarget::Command { domain, .. }
        | PickTarget::SolidFill { domain, .. }
        | PickTarget::FillBehind { domain, .. }
        | PickTarget::NewSolidFill { domain, .. }
        | PickTarget::Request { domain, .. } => *domain,
        PickTarget::Shape(target) => target.domain,
        _ => PickerDomain::Legacy,
    };
    dialog = domain.configure(dialog);
    if let Some(idx) = app.session.active_index() {
        dialog = dialog.canvas(crate::canvas::document_display::CanvasHost::primary(app, idx).canvas_id());
    }
    // The system colour dialog stands in for the picker when Preferences chose it (#19868).
    let id = crate::dialogs::system_color_picker::open(app, dialog, parent);
    live_preview::begin(app, id, &target);
    if matches!(target, PickTarget::Foreground | PickTarget::Background) {
        app.tool_picker_converters.insert(id, profile);
    }
    app.color_targets.insert(id, target);
    id
}

/// Whether the active document is 8-bit or 16-bit Lab, where the picker works in Lab as the reference application's
/// does (#25355). 32-bit Lab is not measured and keeps the RGB picker.
pub(crate) fn lab_document(app: &PhotocraftApp) -> bool {
    use photocraft_doc::{ColorMode, SampleType};
    app.session.active().is_some_and(|st| st.doc.mode == ColorMode::Lab && matches!(st.doc.depth, SampleType::U8 | SampleType::U16))
}

/// Where the foreground and background pickers open: one place for both, the one the last of them was closed at, as in
/// the reference application (#19689). Pickers for other colours keep their own placement.
const TOOL_COLOR_PLACEMENT: SaveKey = SaveKey::new("photocraft.colorPicker.toolColors");

/// Opens the picker for the foreground or background colour.
pub fn open(app: &mut PhotocraftApp, target: &str) -> DialogId {
    let background = target == "background";
    let c = if background { app.session.tools.background } else { app.session.tools.foreground };
    let rgb = [c[0], c[1], c[2]];
    let color = Srgba::from_rgb_array(rgb);
    let mut dialog = if background { ColorPickerDialog::background(color) } else { ColorPickerDialog::foreground(color) };
    dialog = dialog.remember_placement(TOOL_COLOR_PLACEMENT);
    // A colour that was picked as CMYK shows the inks it was picked as, not what its sRGB stand-in converts to (#4196).
    if let Some(inks) = app.session.tools.picked_role_cmyk(usize::from(background)) {
        dialog = dialog.kept(inks_model(inks));
    } else if let Some((model, values)) = app.session.tools.picked_role_model(usize::from(background)) {
        // A black picked as H 220 S 100 B 0 reopens with that hue and saturation, not H 0 S 0 (#19690); a colour
        // picked in a Lab document with its L, a and b (#19720).
        let id = match model {
            RoleModel::Hsb => "hsb",
            RoleModel::Lab => "lab",
        };
        dialog = dialog.kept(ModelValues::new(id, &values));
    }
    let domain = app.session.active().map_or(PickerDomain::Legacy, |st| PickerDomain::for_document(&st.doc));
    launch(app, domain.configure(dialog), None, if background { PickTarget::Background } else { PickTarget::Foreground })
}

/// Opens the foreground colour's picker on `rgb` instead of the foreground: the colour of new type a tool preset set.
pub(crate) fn open_foreground_at(app: &mut PhotocraftApp, rgb: [f32; 3]) -> DialogId {
    let dialog = ColorPickerDialog::foreground(Srgba::from_rgb_array(rgb)).remember_placement(TOOL_COLOR_PLACEMENT);
    let domain = app.session.active().map_or(PickerDomain::Legacy, |st| PickerDomain::for_document(&st.doc));
    launch(app, domain.configure(dialog), None, PickTarget::Foreground)
}

/// Opens the foreground colour's picker on the colour `item` of `library`, without making it the foreground yet.
pub(crate) fn open_library_color(app: &mut PhotocraftApp, library: String, item: String, color: &SwatchColor) -> DialogId {
    let rgb = SwatchConv::new(&app.session).rgb(color);
    let mut dialog = ColorPickerDialog::foreground(Srgba::from_rgb_array(rgb)).remember_placement(TOOL_COLOR_PLACEMENT);
    match color {
        SwatchColor::Cmyk(inks) => dialog = dialog.kept(inks_model(*inks)),
        SwatchColor::Lab(lab) => dialog = dialog.kept(ModelValues::new("lab", lab)),
        _ => {}
    }
    launch(app, dialog, None, PickTarget::LibraryColor { library, item })
}

/// Opens the picker on `rgb` titled `label` for `target`, with `kept` inks as the model values it shows.
pub(crate) fn open_for(app: &mut PhotocraftApp, label: &str, color: Srgba, kept: Option<ModelValues>, target: PickTarget) -> DialogId {
    let mut dialog = ColorPickerDialog::new(target.key(), label.to_owned(), color);
    if let Some(kept) = kept {
        dialog = dialog.kept(kept);
    }
    launch(app, dialog, None, target)
}

/// Opens the picker on `rgb` for something other than the tool colours: OK runs `command` with
/// `params` plus the selected colour in the target command's format.
pub(crate) fn open_for_command(app: &mut PhotocraftApp, label: &str, rgb: [f32; 3], command: &str, params: Value) -> DialogId {
    // The document the picker was opened on: its live canvas preview never shows on another (`color_picker_preview`).
    let active = app.session.active();
    let document = active.map(|st| st.doc.id);
    let domain = active.map_or(PickerDomain::Legacy, |st| PickerDomain::for_document(&st.doc)).for_command(command);
    let target = PickTarget::Command { command: command.into(), params, document, domain };
    open_for(app, label, Srgba::from_rgb_array(rgb), None, target)
}

/// Opens the picker on `rgb` for a colour the shell keeps itself: `cropShield`, `artboardBackground`,
/// `noteColor`, `pasteboard` or `removeOverlayColor` (or `foreground`/`background`). Any other name is refused.
pub(crate) fn open_for_target(app: &mut PhotocraftApp, target: &str, label: &str, rgb: [f32; 3]) -> Result<DialogId, String> {
    let which = match target {
        "foreground" | "background" => return Ok(open(app, target)),
        "cropShield" => PickTarget::CropShield,
        "artboardBackground" => PickTarget::ArtboardBackground,
        "noteColor" => PickTarget::NoteColor,
        "pasteboard" => PickTarget::Pasteboard,
        "removeOverlayColor" => PickTarget::RemoveOverlayColor,
        "pathOptionsColor" => PickTarget::PathOptionsColor,
        other => return Err(format!("unknown colour target: {other}")),
    };
    Ok(open_for(app, label, Srgba::from_rgb_array(rgb), None, which))
}

/// `request` with its title in the app's form, "Color Picker (Vine Color)"; a request with no title keeps the dialog's own,
/// and one that already carries a whole picker title keeps it, so it is not wrapped twice (#31237).
fn titled(request: ColorRequest) -> ColorRequest {
    match request.title.as_ref().map(|name| name.as_str()).filter(|name| !is_picker_title(name)).map(title_for) {
        Some(title) => request.title(title),
        None => request,
    }
}

/// Whether `title` is already a whole picker title, "Color Picker (…)" in the current language.
pub(crate) fn is_picker_title(title: &str) -> bool {
    let Some((before, after)) = tl!("Color Picker ({name})").split_once("{name}") else { return false };
    title.len() > before.len() + after.len() && title.starts_with(before) && title.ends_with(after)
}

/// Ink metadata lives beside its swatch so Reset restores both as one selection.
pub(crate) fn ink_field(key: &str) -> String {
    format!("{key}Cmyk")
}

pub(crate) fn ink_value(color: Srgba, inks: Option<[f32; 4]>) -> FieldValue {
    FieldValue::Text(inks.map(|inks| json!([rgb_hex(color), inks]).to_string()).unwrap_or_default())
}

pub(crate) fn request_inks(fields: &DialogFields, key: &str, color: Srgba) -> Option<[f32; 4]> {
    let (rgb, inks): (String, [f32; 4]) = serde_json::from_str(fields.text(&ink_field(key))?).ok()?;
    (rgb == rgb_hex(color) && inks.iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v))).then_some(inks)
}

/// The colour's name in the picker title when the channel dialog `parent` opens it and its row label doesn't say it: the
/// layer mask's overlay, and a spot channel's ink (#32133). An alpha channel's options keep the row's name, also while
/// Spot Color is chosen there.
fn channel_color_name(app: &PhotocraftApp, parent: &str) -> Option<&'static str> {
    if parent == channel_options_ui::NEW_SPOT {
        return Some(tl!("Spot Color"));
    }
    if parent != channel_options_ui::COMMAND {
        return None;
    }
    let channel = &params::captured(app, channel_options_ui::COMMAND)["channel"];
    if channel.as_str() == Some("mask") {
        return Some(tl!("Mask Color"));
    }
    let index = usize::try_from(channel.as_u64()?).ok()?;
    let channel = app.session.active()?.doc.channels.get(index)?;
    channel.spot.is_some().then(|| tl!("Spot Color"))
}

/// Opens the colour child of `parent`'s `request`; its OK waits for [`answer_for`].
pub(crate) fn open_for_request(app: &mut PhotocraftApp, parent: DialogId, mut request: ColorRequest) -> DialogId {
    let parent_dialog = app.framework.dialogs.get_by_id::<HostedParamDialog>(parent);
    let matte_before = parent_dialog.filter(|dialog| dialog.key() == Some(INDEXED_COLOR) && request.key == MATTE).map(|dialog| {
        request.key = MATTE_COLOR.to_owned();
        request.title = Some(tl!("Matte Color").into());
        dialog.fields().get(MATTE).cloned()
    });
    let domain = match parent_dialog.and_then(StackDialog::key) {
        Some(command @ ("edit.fill" | "edit.stroke")) if request.key == "color" => PickerDomain::for_form(&params::captured(app, command)),
        _ => PickerDomain::Legacy,
    };
    let target = PickTarget::Request { parent, key: request.key.clone(), domain, matte_before };
    let inks = request.color.and_then(|color| request_inks(parent_dialog?.fields(), &request.key, color));
    let name = if request.key == "color" { parent_dialog.and_then(StackDialog::key).and_then(|key| channel_color_name(app, key)) } else { None };
    let request = match name {
        Some(name) => request.title(name),
        None => request,
    };
    let mut dialog = ColorPickerDialog::from_request(titled(request));
    if let Some(inks) = inks {
        dialog = dialog.kept(inks_model(inks));
    }
    launch(app, dialog, Some(parent), target)
}

/// Whether `parent`'s Matte Color picker, opened by choosing Custom…, is open while the Matte is still the one it was
/// chosen over (a later Matte from automation is not overridden, as in [`commit`]).
pub(crate) fn matte_pending(app: &PhotocraftApp, parent: DialogId) -> bool {
    let Some(dialog) = app.framework.dialogs.get_by_id::<HostedParamDialog>(parent) else { return false };
    find(app, |target| {
        matches!(target, PickTarget::Request { parent: p, matte_before: Some(before), .. } if *p == parent && before.as_ref() == dialog.fields().get(MATTE))
    })
    .is_some()
}

/// The confirmed colour of the child opened for `parent`, once, with the request's key. The first answer
/// in push order; a parent has one picker child at a time.
pub(crate) fn answer_for(app: &mut PhotocraftApp, parent: DialogId) -> Option<(String, Srgba)> {
    let i = app.color_answers.iter().position(|(p, ..)| *p == parent)?;
    let (_, key, color) = app.color_answers.remove(i);
    Some((key, color))
}

/// Opens the picker for a colour row of `window`, which the app holds itself (no parent dialog).
pub(crate) fn open_for_window(app: &mut PhotocraftApp, window: PickWindow, request: ColorRequest) -> DialogId {
    let target = PickTarget::Window { window, key: request.key.clone() };
    launch(app, ColorPickerDialog::from_request(titled(request)), None, target)
}

/// The oldest confirmed colour of `window`'s picker, once.
pub(crate) fn answer_for_window(app: &mut PhotocraftApp, window: PickWindow) -> Option<(String, Srgba)> {
    answer_for(app, window.answers())
}

/// Cancels the picker `window` opened, when it is still open (the window closed over it).
pub(crate) fn cancel_window_picker(app: &mut PhotocraftApp, ctx: &egui::Context, window: PickWindow) {
    if let Some((id, _)) = find(app, |t| matches!(t, PickTarget::Window { window: w, .. } if *w == window)) {
        app.framework.dialogs.cancel_by_id(ctx, id);
    }
}

/// Whether `window`'s picker is open, as the dialog host knows it.
pub(crate) fn window_picker_open(app: &PhotocraftApp, window: PickWindow) -> bool {
    app.color_targets
        .iter()
        .any(|(id, t)| matches!(t, PickTarget::Window { window: w, .. } if *w == window) && app.framework.dialogs.get_by_id::<ColorPickerDialog>(*id).is_some())
}

/// What `window` shows of its picker, for the content version of the region that holds it: the colour its open
/// picker shows (`None` while none is open) and how many of its answers wait. A settled region runs again when either
/// changes, so it previews the picker's colour and takes its answer without input of its own.
pub(crate) fn window_picker_state(app: &PhotocraftApp, window: PickWindow) -> (Option<Option<[u32; 4]>>, usize) {
    let shown = find(app, |t| matches!(t, PickTarget::Window { window: w, .. } if *w == window)).map(|(id, _)| {
        app.framework.dialogs.get_by_id::<ColorPickerDialog>(id).and_then(ColorPickerDialog::current).map(|picked| {
            let c = picked.color;
            [c.r, c.g, c.b, c.a].map(f32::to_bits)
        })
    });
    let waiting = app.color_answers.iter().filter(|(parent, ..)| *parent == window.answers()).count();
    (shown, waiting)
}

/// What a picker shows: the dialog, its colour and the inks it was picked as.
pub(crate) type ShownKey = (DialogId, [u32; 4], Option<[u32; 4]>);

/// What picker `id` shows, for the canvas version of a preview that follows it (`region_versions::canvas`): a drag in
/// the picker changes its colour with no command and no input to the canvas.
pub(crate) fn shown_key(app: &PhotocraftApp, id: DialogId) -> Option<ShownKey> {
    let picked = app.framework.dialogs.get_by_id::<ColorPickerDialog>(id)?.current()?;
    Some((id, picked.color.to_array().map(f32::to_bits), inks_of(&picked).map(|inks| inks.map(f32::to_bits))))
}

/// The Color Picker, when it is the top dialog (another dialog opened over it takes the input).
pub(crate) fn top(app: &PhotocraftApp) -> Option<DialogId> {
    let id = app.framework.dialogs.stack().top()?;
    app.framework.dialogs.get_by_id::<ColorPickerDialog>(id).map(|_| id)
}

/// What picker `id` is for, while it is one of this module's.
pub(crate) fn target(app: &PhotocraftApp, id: DialogId) -> Option<&PickTarget> {
    app.color_targets.get(&id)
}

/// The topmost open picker of this module whose target `matches`.
pub(crate) fn find(app: &PhotocraftApp, matches: impl Fn(&PickTarget) -> bool) -> Option<(DialogId, PickTarget)> {
    app.framework
        .dialogs
        .stack()
        .ids()
        .filter(|id| app.framework.dialogs.get_by_id::<ColorPickerDialog>(*id).is_some())
        .filter_map(|id| app.color_targets.get(&id).filter(|t| matches(t)).map(|t| (id, t.clone())))
        .last()
}

/// Opens the "Closest value inserted" alert over every open picker that holds a value typed past its field's range
/// (#16741, #16739): this module's pickers and the ones other dialogs open on their own (Layer Style, text styles).
fn show_range_alerts(app: &mut PhotocraftApp) {
    let dialogs = &app.framework.dialogs;
    let ids: Vec<DialogId> = dialogs.stack().ids().filter(|id| dialogs.get_by_id::<ColorPickerDialog>(*id).is_some()).collect();
    for id in ids {
        if let Some(alert) = app.framework.dialogs.get_mut_by_id::<ColorPickerDialog>(id).and_then(ColorPickerDialog::take_range_alert) {
            let _ = crate::dialogs::alerts::show(app, alert);
        }
    }
}

/// Once per pass: opens the range alerts of all open pickers, serves each of this module's pickers' Add to Swatches
/// and canvas eyedropper request, previews the picked colours in their parents, and commits the pickers that
/// finished. A second pass in one frame finds nothing new: every request is taken from the dialog once.
pub(crate) fn take(app: &mut PhotocraftApp, _ctx: &egui::Context) {
    show_range_alerts(app);
    if app.color_targets.is_empty() {
        return;
    }
    let ids: Vec<DialogId> = app.color_targets.keys().copied().collect();
    for &id in &ids {
        let Some(d) = app.framework.dialogs.get_mut_by_id::<ColorPickerDialog>(id) else { continue };
        let swatch = d.take_add_to_swatches();
        let dropper = d.requests().take_eyedropper();
        if let Some(picked) = swatch {
            crate::swatches_ui::add_from_picker(app, picked);
        }
        if let Some(request) = dropper {
            crate::dialogs::canvas_input::arm_dropper(app, id, request.key);
        }
    }
    // A picker armed during a canvas gesture makes the Eyedropper current once the gesture ends.
    crate::dialogs::canvas_input::dropper_tool(app);
    for &id in &ids {
        follow_active_profile(app, id);
    }
    live_preview::sync(app);
    for id in ids {
        match app.framework.dialogs.take_by_id::<ColorPickerDialog>(id) {
            Some(DialogResult::Ok(ColorPickerResult { picked, .. })) => close(app, id, Some(picked)),
            Some(DialogResult::Cancel) => close(app, id, None),
            Some(_) => close(app, id, None),
            None => {
                if app.framework.dialogs.get_by_id::<ColorPickerDialog>(id).is_none() {
                    close(app, id, None);
                }
            }
        }
    }
}

/// Picker `id` is closed: stops its preview and dropper, and commits `picked` (OK) to its target.
fn close(app: &mut PhotocraftApp, id: DialogId, picked: Option<PickedColor>) {
    live_preview::end(app, id);
    // The dropper is one app-wide arm; a closing picker releases it.
    crate::dialogs::canvas_input::disarm_dropper(app);
    let profile = app.tool_picker_converters.remove(&id);
    let Some(target) = app.color_targets.remove(&id) else { return };
    let Some(picked) = picked else { return };
    // A colour that applies to nothing is not a colour used, so it stays out of the Recently Used Colors too.
    if matches!(target, PickTarget::Inapplicable) {
        return;
    }
    // Edited inks of a tool colour settle through the working profile first, so the swatch and the history agree.
    let (picked, profile) = match target {
        PickTarget::Foreground | PickTarget::Background => settle_inks(app, matches!(target, PickTarget::Background), &picked, profile),
        _ => (picked, profile),
    };
    match commit(app, profile, target, &picked) {
        // A colour picked in the Color Picker joins the Recently Used Colors, as in Photoshop.
        Ok(_) => crate::paint_picker::remember(app, picked.color.to_rgb_array()),
        Err(e) => {
            app.ui.status = e;
            app.ui.status_error = true;
        }
    }
}

fn set_tool_color(app: &mut PhotocraftApp, which: &str, picked: &PickedColor, profile: Option<CmykConverter>) -> Result<Value, String> {
    let r = store_tool_color(app, which, picked, profile)?;
    if which == "foreground" {
        crate::apply_color::foreground_changed(app, None);
    }
    Ok(r)
}

/// Makes `picked` the foreground or background colour and recolours nothing with it.
fn store_tool_color(app: &mut PhotocraftApp, which: &str, picked: &PickedColor, profile: Option<CmykConverter>) -> Result<Value, String> {
    let mut params = json!({ which: picked.color.to_rgb_array() });
    if app.session.active().is_some_and(|state| PickerDomain::for_document(&state.doc) == PickerDomain::Float32) {
        params["exactRgb"] = Value::Bool(true);
    }
    // The CMYK values the person entered stay the colour's inks: a CMYK document is filled with them (#4196).
    if let Some(inks) = inks_of(picked) {
        params[format!("{which}Cmyk")] = json!(inks);
    }
    // The HSB values typed stay with the colour, so black keeps its hue and saturation on a reopen (#19690).
    if let Some(m) = picked.model.as_ref().filter(|m| m.model == "hsb") {
        params[format!("{which}Hsb")] = json!(&m.values[..3]);
    }
    // In a Lab document the Lab values typed or sampled stay with the colour, not their sRGB round trip (#19720).
    if let Some(m) = picked.model.as_ref().filter(|m| m.model == "lab" && lab_document(app)) {
        params[format!("{which}Lab")] = json!(&m.values[..3]);
    }
    let target = if which == "foreground" { PickTarget::Foreground } else { PickTarget::Background };
    // Typed inks stay tied to the profile the picker converted them with, so another document's profile never reinterprets them.
    let r = app.run("tools.setColors", params)?;
    if let Some(entered_through) = profile.filter(|_| inks_of(picked).is_some()) {
        remember_ink_converter(app, &target, entered_through);
    }
    Ok(r)
}

/// OK: apply `picked` to what picker `id` was opened for.
fn commit(app: &mut PhotocraftApp, profile: Option<CmykConverter>, target: PickTarget, picked: &PickedColor) -> Result<Value, String> {
    let color = rgb_hex(picked.color);
    match &target {
        PickTarget::Foreground => set_tool_color(app, "foreground", picked, profile),
        PickTarget::Background => set_tool_color(app, "background", picked, profile),
        PickTarget::Command { command, params, document, domain } => {
            // The Count swatch's OK can make a first group (#33358), and the Fill swatch's fills a Background: both stay on
            // their document at any depth, so one that became active meanwhile (an OS Open event) is not changed.
            let bound = *domain != PickerDomain::Legacy || command == "count.setGroup" || command == photocraft_engine::background_cmds::REPLACE;
            if bound && *document != app.session.active().map(|st| st.doc.id) {
                return Err(tl!("The Color Picker's document is no longer active.").to_string());
            }
            // The swatch opened with no group asks for the first one, and one opened for a group asks for that group: a group
            // made or removed since is not what it was opened for (`count.setGroup` would recolour another, or make a new one).
            if command == "count.setGroup" {
                let has_groups = app.session.active().is_some_and(|st| !st.doc.measurement.count_groups.is_empty());
                let for_a_group = params.get("group").is_some();
                if has_groups != for_a_group {
                    return Err(tl!("The document's count groups changed, so the Color Picker's colour was not applied.").to_string());
                }
            }
            let shown = crate::color_picker_preview::shown_for(app, &target, picked);
            let mut p = if params.is_object() { params.clone() } else { json!({}) };
            p["color"] = domain.color_value(picked.color);
            // Only the Properties panel opens a picker for an artboard's background: its OK follows the panel's rule.
            let r = match command.as_str() {
                "layer.artboard.set" => crate::artboard_ui::set_from_properties(app, p)?,
                _ => app.run(command, p)?,
            };
            // The canvas already shows this edit (the live preview): refresh only what it changed.
            if let Some((doc, key)) = shown {
                crate::canvas::shown_as_document(app, doc, |k| k == key);
            }
            Ok(r)
        }
        PickTarget::LibraryColor { library, item } => {
            let rgb = picked.color.to_rgb_array();
            let typed = crate::swatches_ui::typed_model(picked);
            // A colour that was not changed stays in the model it has, which can be one the picker keeps no values of.
            let stored = app.session.libraries().ok().and_then(|libraries| libraries.asset(library, item).ok());
            let unchanged = |asset: Asset| matches!(asset, Asset::Color { color } if hex(SwatchConv::new(&app.session).rgb(&color)) == rgb_hex(picked.color));
            if typed.is_some() || !stored.is_some_and(unchanged) {
                let color = typed.unwrap_or_else(|| json!({ "model": "rgb", "values": rgb.map(|v| v * 255.0) }));
                // First, as this can fail: the foreground is not another colour than the library's then.
                app.run("library.setColor", json!({ "library": library, "item": item, "color": color }))?;
            }
            let r = store_tool_color(app, "foreground", picked, profile)?;
            crate::type_tool::forget_new_type_color(app);
            Ok(r)
        }
        PickTarget::Shape(t) => crate::shape_fill_ui::confirm(app, t, picked),
        PickTarget::ShapeGradientStop(t) => crate::shape_fill_ui::confirm_gradient_stop(app, t, picked),
        PickTarget::SolidFill { document, layer, domain } => crate::solid_fill_ui::confirm(app, *document, *layer, *domain, picked),
        PickTarget::NewSolidFill { document, domain } => crate::solid_fill_ui::confirm_new(app, *document, *domain, picked),
        PickTarget::FillBehind { document, layer, domain } => crate::solid_fill_ui::confirm_fill_behind(app, *document, *layer, *domain, picked),
        PickTarget::Request { parent, key, domain, matte_before } => {
            if let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(*parent) {
                // Commit Custom… and its colour in the same history step. Keep any later Matte choice from automation.
                if matte_before.as_ref().is_some_and(|before| before.as_ref() == dialog.fields().get(MATTE)) {
                    dialog.set_field(MATTE, FieldValue::from("custom"));
                }
                // The colour goes in with its inks at once, so an OK of the parent right after this one (an agent's next
                // request, before a dialog pass has taken the answer) fills with it; a row with opacity keeps its own.
                let [r, g, b] = picked.color.to_rgb_array();
                let value = match dialog.fields().get(key) {
                    Some(FieldValue::Rgba([.., a])) => FieldValue::Rgba([r, g, b, *a]),
                    _ => FieldValue::Color([r, g, b]),
                };
                dialog.set_field(key.clone(), value);
                dialog.set_field(ink_field(key), ink_value(picked.color, inks_of(picked)));
            }
            app.color_answers.push((*parent, key.clone(), picked.color));
            Ok(json!({ "color": domain.color_value(picked.color) }))
        }
        PickTarget::Window { window, key } => {
            app.color_answers.push((window.answers(), key.clone(), picked.color));
            Ok(json!({ "color": color }))
        }
        PickTarget::CropShield => {
            crate::crop_ui::set_shield_color(app, &color)?;
            Ok(json!({ "color": color }))
        }
        // The Artboard tool's custom background for the boards it draws (#11385).
        PickTarget::ArtboardBackground => {
            let shown = crate::artboard_tool::bar::shown_background(app).1;
            let unchanged = parse_hex(&shown).map(hex).as_deref() == Some(color.as_str());
            crate::artboard_tool::bar::set_custom_background_from_picker(app, &color, unchanged)
        }
        PickTarget::FrameToolStroke => {
            crate::frame_tool::confirm_stroke_color(app, picked.color);
            Ok(json!({ "color": color }))
        }
        PickTarget::FrameStroke { document, layer } => crate::frame_tool::confirm_frame_stroke_color(app, *document, *layer, picked.color),
        // The Note tool's colour (#2144): with a note selected it recolours that note, one "Note Color" step; with none it
        // is the default for new notes (#11790).
        PickTarget::NoteColor => {
            let rgb = picked.color.to_rgb_array();
            if let Some(i) = crate::analysis::selected_note(app) {
                // OK on the colour the bar shows leaves the note's own (possibly finer) colour alone.
                if hex(app.ui.analysis.note_color) == hex(rgb) {
                    return Ok(json!({ "color": color }));
                }
                app.run("notes.set", json!({"index": i, "color": hex(rgb)}))?;
            } else {
                app.ui.analysis.note_default_color = rgb;
            }
            app.ui.analysis.note_color = rgb;
            Ok(json!({ "color": color }))
        }
        // The pasteboard menu's Select Custom Color…: the custom colour of the current slot, and use it there.
        PickTarget::Pasteboard => {
            let slot = crate::prefs_ui::active_pasteboard_slot(app);
            app.run("prefs.set", json!({"values": {slot.color_key(): "custom", slot.custom_color_key(): color}}))
        }
        // Remove tool › Overlay options: the colour of its overlay over the brushed area (#12549).
        PickTarget::RemoveOverlayColor => {
            app.ui.tool_options.remove_overlay_color = Some(picked.color.to_rgb_array());
            Ok(json!({ "color": color }))
        }
        // The Path Options gear's Color swatch in a tool's gear: the colour the path overlay draws its line in (#25230).
        PickTarget::PathOptionsColor => {
            app.ui.tool_options.path_options.color = Some(picked.color.to_rgb_array().map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8));
            Ok(json!({ "color": color }))
        }
        PickTarget::Inapplicable => Ok(json!({})),
    }
}

/// Helpers for tests that drive a picker; OK and Cancel go through `dialogs::testing`.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    /// Sets picker `id`'s colour to `hex` (`#rrggbb`), as an edit would; the opacity stays what the picker shows.
    pub fn set_color(app: &mut PhotocraftApp, id: DialogId, hex: &str) {
        let rgb = parse_hex(hex).expect("a colour");
        let picker = app.framework.dialogs.get_mut_by_id::<ColorPickerDialog>(id).expect("the picker is open");
        let alpha = picker.current().map_or(1.0, |c| c.color.a);
        picker.set_color(PickedColor::rgb(Srgba { a: alpha, ..Srgba::from_rgb_array(rgb) }));
    }

    /// The colour picker `id` shows now.
    pub fn current(app: &PhotocraftApp, id: DialogId) -> Option<PickedColor> {
        app.framework.dialogs.get_by_id::<ColorPickerDialog>(id)?.current()
    }
}

#[cfg(test)]
#[path = "layer_mask_display_options_picker_title_tests.rs"]
mod layer_mask_display_options_picker_title_tests;

pub(crate) mod live_preview;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod screen_button_tests;

#[cfg(test)]
mod range_alert_tests;

#[cfg(test)]
#[path = "color_picker_swatch_name_tests.rs"]
mod swatch_name_tests;

#[cfg(test)]
#[path = "color_picker_eyedropper_tool_tests.rs"]
mod eyedropper_tool_tests;

#[cfg(test)]
#[path = "color_picker_hsb_black_reopen_tests.rs"]
mod hsb_black_reopen_tests;

#[cfg(test)]
#[path = "color_picker_lab_focus_tests.rs"]
mod lab_focus_tests;

#[cfg(test)]
#[path = "color_picker_lab_model_tests.rs"]
mod lab_model_tests;

#[cfg(test)]
#[path = "color_picker_lab16_tests.rs"]
mod lab16_tests;
