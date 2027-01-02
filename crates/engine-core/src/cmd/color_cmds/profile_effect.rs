//! Convert to Profile with a profile that is not a destination but an effect: a device link
//! (#27657) runs the document's colours through its table and nothing else, and an abstract
//! profile (#27658) is applied between the document's profile and itself (document → Lab →
//! abstract → document). Either way the document keeps its mode and its profile.
//!
//! Only what was measured in the reference application runs: 8-bit documents, links whose input
//! and output are the document's mode (RGB or CMYK), and Lab to Lab abstract profiles on RGB
//! documents. Every other case is refused before anything changes.
//!
//! craft-cms refuses both classes as a source or destination, so the pipelines are put together
//! here from its public parts (the profile's own table stages and [`Transform::from_pipeline`]).

use craft_cms::pipeline::{Pipeline, Stage};
use craft_cms::profile::{Lut, LutKind};
use craft_cms::{Pcs, ProfileClass, TransformOptions};
use photocraft_doc::{Layer, LayerContent};

use super::{
    ColorMode, ColorSpace, Document, EngineError, Intent, PixelFormat, Profile, Result, SampleType, Transform, cms_err, convert_model_colors, convert_surface,
    mode_space, profile_dither,
};

/// What Convert to Profile does with a profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Target {
    /// The document's new profile: the colours convert to it and the document is tagged with it.
    Profile,
    /// An n-colour profile: the document becomes Multichannel (#27660).
    NColour,
    /// A device link: the colours go through the link only (#27657).
    Link,
    /// An abstract profile: its effect is applied in Lab (#27658).
    Abstract,
}

impl Target {
    pub(super) fn of(dst: &Profile) -> Self {
        match (dst.class, dst.color_space) {
            (ProfileClass::DeviceLink, _) => Self::Link,
            (ProfileClass::Abstract, _) => Self::Abstract,
            (_, ColorSpace::Color(_)) => Self::NColour,
            _ => Self::Profile,
        }
    }

    /// The `effect` key of the command's reply, for the two targets that keep the document's profile.
    pub(super) fn effect_id(self) -> Option<&'static str> {
        match self {
            Self::Link => Some("deviceLink"),
            Self::Abstract => Some("abstract"),
            Self::Profile | Self::NColour => None,
        }
    }
}

fn space_name(space: ColorSpace) -> String {
    match space {
        ColorSpace::Rgb => "RGB".into(),
        ColorSpace::Cmyk => "CMYK".into(),
        ColorSpace::Gray => "Grayscale".into(),
        ColorSpace::Color(n) => format!("{n}-colour"),
        other => format!("{other:?}"),
    }
}

fn mode_name(mode: ColorMode) -> String {
    match mode {
        ColorMode::Rgb => "RGB".into(),
        ColorMode::Cmyk => "CMYK".into(),
        other => format!("{other:?}"),
    }
}

/// The table of `luts` that `intent` uses: its own, or the first (as craft-cms picks; a device
/// link or an abstract profile usually has only that one).
fn lut_for(luts: &[Option<Lut>; 3], intent: Intent) -> Option<&Lut> {
    let own = match intent {
        Intent::Perceptual => 0,
        Intent::RelativeColorimetric | Intent::AbsoluteColorimetric => 1,
        Intent::Saturation => 2,
    };
    luts.get(own).and_then(Option::as_ref).or_else(|| luts.iter().flatten().next())
}

/// The table a device link runs `doc` through, or why Convert to Profile refuses the pair.
fn link_table<'a>(doc: &Document, link: &'a Profile, intent: Intent) -> Result<&'a Lut> {
    let refuse =
        |why: String| Err(EngineError::Other(format!("Convert to Profile with the device link profile `{}` is not available: {why}", link.description)));
    if !matches!(doc.mode, ColorMode::Rgb | ColorMode::Cmyk | ColorMode::Grayscale | ColorMode::Lab) {
        return refuse(format!("device links are not applied to {} documents", mode_name(doc.mode)));
    }
    let input = link.color_space;
    if input != mode_space(doc.mode) {
        return refuse(format!("it takes {} colours and the document is {}", space_name(input), mode_name(doc.mode)));
    }
    match crate::installed_profiles::link_output(link) {
        Some(output) if output == input => {}
        Some(output) => {
            return refuse(format!(
                "it goes from {} to {}, and a device link that changes the colour mode is not supported",
                space_name(input),
                space_name(output)
            ));
        }
        None => return refuse("its output colour space cannot be read".into()),
    }
    if !matches!(doc.mode, ColorMode::Rgb | ColorMode::Cmyk) {
        return refuse(format!("device links are applied to RGB and CMYK documents only for now (this one is {})", mode_name(doc.mode)));
    }
    if doc.depth != SampleType::U8 {
        return refuse(format!("device links are applied to 8-bit documents only for now (this one has {} bits)", doc.depth.bits()));
    }
    let channels = doc.mode.color_channels();
    match lut_for(&link.a2b, intent) {
        Some(lut) if lut.inputs == channels && lut.outputs == channels => Ok(lut),
        Some(lut) => refuse(format!("its table has {} inputs and {} outputs, not {channels} of each", lut.inputs, lut.outputs)),
        None => refuse("it has no AToB table".into()),
    }
}

/// The table of an abstract profile that is applied to `doc`, or why Convert to Profile refuses the pair.
fn abstract_table<'a>(doc: &Document, effect: &'a Profile, intent: Intent) -> Result<&'a Lut> {
    let refuse =
        |why: String| Err(EngineError::Other(format!("Convert to Profile with the abstract profile `{}` is not available: {why}", effect.description)));
    if doc.mode != ColorMode::Rgb || doc.depth != SampleType::U8 {
        return refuse(format!(
            "abstract profiles are applied to 8-bit RGB documents only for now (this one is {}-bit {})",
            doc.depth.bits(),
            mode_name(doc.mode)
        ));
    }
    if effect.color_space != ColorSpace::Lab || effect.pcs != Pcs::Lab {
        return refuse(format!(
            "only abstract profiles from Lab to Lab are supported (this one goes from {} to {:?})",
            space_name(effect.color_space),
            effect.pcs
        ));
    }
    // The effect is applied in the document's profile. One that is embedded but cannot be read, or
    // does not fit the mode, would silently become the working space while the broken tag stays;
    // the ordinary conversion replaces such a tag, this route cannot.
    if doc.icc_profile.is_some() && super::embedded_profile(doc).is_none() {
        return refuse("the document's own profile cannot be read or does not fit its colour mode; assign a profile first".into());
    }
    match lut_for(&effect.a2b, intent) {
        Some(lut) if lut.inputs == 3 && lut.outputs == 3 => Ok(lut),
        Some(lut) => refuse(format!("its table has {} inputs and {} outputs, not 3 of each", lut.inputs, lut.outputs)),
        None => refuse("it has no AToB table".into()),
    }
}

/// Refuses a document or a profile the effect does not support, before anything changes: builds
/// the same transform the command will (tables, and the document profile's way to and from Lab)
/// and drops it. `Ok` for the targets that are not an effect.
pub(super) fn admit(doc: &Document, doc_profile: &Profile, dst: &Profile, target: Target, intent: Intent) -> Result<()> {
    transform(doc, doc_profile, dst, target, intent).map(|_| ())
}

/// The first Smart Object of `doc`, hidden and nested ones included.
pub(super) fn first_placed(doc: &Document) -> Option<&Layer> {
    let mut pending: Vec<&Layer> = doc.layers.iter().collect();
    while let Some(layer) = pending.pop() {
        if matches!(layer.content, LayerContent::Smart(_)) {
            return Some(layer);
        }
        if let Some(children) = layer.children() {
            pending.extend(children);
        }
    }
    None
}

/// Refuses an effect on a document that keeps a Smart Object. The effect would change only the
/// object's displayed pixels: the next render (a transform, a smart filter edit, a source update)
/// draws it again from its source in the document's unchanged profile, and the effect is gone.
/// With `freezes_placed` (Flatten or Rasterize Smart Objects) the objects become pixels first, so
/// the effect stays. `Ok` for the targets that are not an effect.
pub(super) fn admit_placed(doc: &Document, dst: &Profile, target: Target, freezes_placed: bool) -> Result<()> {
    let kind = match target {
        Target::Link => "device link",
        Target::Abstract => "abstract",
        Target::Profile | Target::NColour => return Ok(()),
    };
    let Some(layer) = first_placed(doc).filter(|_| !freezes_placed) else { return Ok(()) };
    Err(EngineError::Other(format!(
        "Convert to Profile with the {kind} profile `{}` is not available: the Smart Object `{}` would lose the effect when it is drawn again; rasterize Smart Objects (`rasterizePlaced`) or flatten the image (`flatten`) first",
        dst.description, layer.name
    )))
}

/// The document's colours through the effect: device values in, device values of the same mode
/// out. `doc_profile` is the profile the document's colours are in (only the abstract route
/// reads it). `None` for the targets that are not an effect.
///
/// - A device link is its table alone, with no conversion before or after it.
/// - An abstract profile sits between the document profile's two directions, in Lab. Black point
///   compensation is not applied on either side: craft-cms keeps that step to itself, and for
///   the measured case (sRGB, whose black is zero) it changes nothing.
pub(super) fn transform(doc: &Document, doc_profile: &Profile, dst: &Profile, target: Target, intent: Intent) -> Result<Option<Transform>> {
    let (inputs, stages) = match target {
        Target::Profile | Target::NColour => return Ok(None),
        Target::Link => {
            let lut = link_table(doc, dst, intent)?;
            (lut.inputs, lut.stages.clone())
        }
        Target::Abstract => {
            let lut = abstract_table(doc, dst, intent)?;
            let (mut stages, pcs) = doc_profile.device_to_pcs(intent).map_err(cms_err)?;
            if pcs == Pcs::Xyz {
                stages.push(Stage::XyzToLab);
            }
            // The table reads and writes encoded Lab: the legacy 16-bit encoding in a `mft2` tag,
            // the v4 one otherwise.
            let (encode, decode) = match lut.kind {
                LutKind::Lut16 => (Stage::EncodeLabV2, Stage::DecodeLabV2),
                _ => (Stage::EncodeLabV4, Stage::DecodeLabV4),
            };
            stages.push(encode);
            stages.extend(lut.stages.iter().cloned());
            stages.push(decode);
            let (back, pcs) = doc_profile.pcs_to_device(intent).map_err(cms_err)?;
            if pcs == Pcs::Xyz {
                stages.push(Stage::LabToXyz);
            }
            stages.extend(back);
            (doc_profile.channels(), stages)
        }
    };
    let mut stages = stages;
    stages.push(Stage::Clamp01);
    let pipeline = Pipeline::new(inputs, stages).map_err(cms_err)?;
    if pipeline.outputs() != inputs || inputs != doc.mode.color_channels() {
        return Err(EngineError::Other(format!("the profile `{}` does not keep the document's {inputs} colour channels", dst.description)));
    }
    Transform::from_pipeline(pipeline, TransformOptions { intent, bpc: false, precise_float: true }).map(Some).map_err(cms_err)
}

/// Runs every colour of `doc` through `t`: the pixels of every layer, hidden ones too, and the
/// colours the model holds in the document's mode (fill, type, shape and effect colours). Mode,
/// depth and profile stay. A colour the model holds in another mode stays as it is, as in a
/// conversion between two profiles of one mode: in a CMYK document those are the RGB stops of
/// gradients, which a CMYK link therefore does not reach (not measured).
pub(super) fn apply(doc: &mut Document, t: &Transform, dither: bool) -> Result<()> {
    if dither {
        return profile_dither::convert_through(doc, t);
    }
    let mode = doc.pixel_format().mode;
    crate::image_cmds::for_each_surface(&mut doc.layers, false, &mut |surface, _| {
        // As the ordinary conversion does it, with the mode it leaves being the one it lands in.
        *surface = convert_surface(surface, mode, PixelFormat { mode, ..surface.format() }, t);
    });
    convert_model_colors(doc, mode, mode, t);
    Ok(())
}
