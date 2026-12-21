//! RGB Color Lookup pipelines for the ICC.1:2022 abstract and DeviceLink profile classes.

use std::sync::{Arc, Mutex, OnceLock, Weak};

use craft_cms::pipeline::{Pipeline, Stage};
use craft_cms::profile::LutKind;
use craft_cms::{Builtin, ColorSpace, Intent, Pcs, Profile, ProfileClass};
use photocraft_doc::adjust::{LutFormat, LutSource};

/// Cap profile file bytes before parsing; the ICC parser also limits decoded tables.
pub const MAX_PROFILE_BYTES: usize = 32 << 20;

/// Build or retrieve the exact RGB pipeline for the retained ICC file. The cache follows the
/// lifetime of the embedded bytes, so repainting an adjustment does not reparse the profile.
pub fn transform(source: &LutSource) -> Result<Arc<Pipeline>, String> {
    type Transform = Result<Arc<Pipeline>, String>;
    type Entry = (Weak<Vec<u8>>, LutFormat, Transform);
    static CACHE: OnceLock<Mutex<Vec<Entry>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Mutex::default);
    let mut entries = cache.lock().unwrap_or_else(|e| e.into_inner());
    entries.retain(|(bytes, _, _)| bytes.strong_count() != 0);
    if let Some((_, _, pipeline)) = entries.iter().find(|(bytes, format, _)| bytes.as_ptr() == Arc::as_ptr(&source.bytes) && *format == source.format) {
        return pipeline.clone();
    }
    let pipeline = build(source).map(Arc::new);
    entries.push((Arc::downgrade(&source.bytes), source.format, pipeline.clone()));
    pipeline
}

// The pinned CMS drops the matrix of legacy AToB tables, even for XYZ input.
// Inspect the same first A2B0 tag as Profile::parse and fail closed if it is not identity.
fn legacy_matrix_is_identity(bytes: &[u8]) -> Option<bool> {
    let count = u32::from_be_bytes(bytes.get(128..132)?.try_into().ok()?) as usize;
    let tag = bytes.get(132..)?.chunks_exact(12).take(count).find(|tag| tag.starts_with(b"A2B0"))?;
    let offset = u32::from_be_bytes(tag.get(4..8)?.try_into().ok()?) as usize;
    let matrix = bytes.get(offset..)?.get(12..48)?;
    Some(matrix.chunks_exact(4).enumerate().all(|(i, value)| {
        let expected = if i % 4 == 0 { 1u32 << 16 } else { 0 };
        value == expected.to_be_bytes()
    }))
}

fn build(source: &LutSource) -> Result<Pipeline, String> {
    let class = match source.format {
        LutFormat::AbstractProfile => ProfileClass::Abstract,
        LutFormat::DeviceLinkProfile => ProfileClass::DeviceLink,
        _ => return Err("Choose an Abstract or Device Link ICC profile.".into()),
    };
    let bytes = &source.bytes;
    if bytes.len() > MAX_PROFILE_BYTES {
        return Err("The ICC profile exceeds the 32 MiB limit.".into());
    }
    let declared_size = bytes.get(..4).and_then(|data| <[u8; 4]>::try_from(data).ok()).map(u32::from_be_bytes);
    if !declared_size.is_some_and(|size| (132..=bytes.len()).contains(&(size as usize))) {
        return Err("The ICC profile is truncated or has an invalid size.".into());
    }
    let profile = Profile::parse(bytes).map_err(|e| e.to_string())?;
    if profile.class != class {
        return Err(match class {
            ProfileClass::Abstract => "The selected profile is not an abstract profile.",
            _ => "The selected profile is not a device link profile.",
        }
        .into());
    }
    let lut = profile.a2b[0].as_ref().ok_or("The ICC profile has no AToB0 transform.")?;
    let stages = match class {
        ProfileClass::DeviceLink => {
            // ICC.1 section 7.2.7 uses the PCS header field as the output device space for a link.
            if profile.color_space != ColorSpace::Rgb || bytes.get(20..24) != Some(b"RGB ") {
                return Err("Color Lookup requires an RGB-to-RGB device link profile.".into());
            }
            lut.stages.clone()
        }
        _ => {
            if !matches!(bytes.get(20..24), Some(b"XYZ " | b"Lab ")) {
                return Err("An abstract profile must produce Lab or XYZ colors.".into());
            }
            if profile.color_space == ColorSpace::Xyz && matches!(lut.kind, LutKind::Lut8 | LutKind::Lut16) && legacy_matrix_is_identity(bytes) != Some(true) {
                return Err("Color Lookup cannot apply this abstract profile's XYZ matrix.".into());
            }
            let srgb = Builtin::Srgb.profile();
            let intent = Intent::RelativeColorimetric;
            let (mut stages, _) = srgb.device_to_pcs(intent).map_err(|e| e.to_string())?;
            match profile.color_space {
                ColorSpace::Xyz => stages.push(Stage::EncodeXyz),
                ColorSpace::Lab => {
                    stages.push(Stage::XyzToLab);
                    stages.push(if lut.kind == LutKind::Lut16 { Stage::EncodeLabV2 } else { Stage::EncodeLabV4 });
                }
                _ => return Err("An abstract profile must take Lab or XYZ colors.".into()),
            }
            let (effects, pcs) = profile.device_to_pcs(Intent::Perceptual).map_err(|e| e.to_string())?;
            stages.extend(effects);
            if pcs == Pcs::Lab {
                stages.push(Stage::LabToXyz);
            }
            let (rgb, _) = srgb.pcs_to_device(intent).map_err(|e| e.to_string())?;
            stages.extend(rgb);
            stages
        }
    };
    let pipeline = Pipeline::new(3, stages).map_err(|e| e.to_string())?;
    if pipeline.outputs() != 3 {
        return Err("Color Lookup requires a three-channel ICC output.".into());
    }
    Ok(pipeline)
}
