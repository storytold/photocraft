//! The contents of a smart object in the inks of the CMYK document that holds it, as the canvas draws them (#31730):
//! composited in their own mode, then converted through the two profiles. Going through RGB would split every colour
//! into other inks.

use craft_cms::{ColorSpace, Intent, Profile, SampleKind, Transform};
use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::Document;
use photocraft_raster::{Interrupt, Surface};

/// The composite of `contents` in `fmt`, the format of a CMYK document with the ICC profile `destination`. `None` when
/// the profiles can't be connected, or the save was cancelled.
pub(super) fn composite(contents: &Document, fmt: PixelFormat, destination: Option<&[u8]>, ctl: &Interrupt) -> Option<Surface> {
    let own = contents.pixel_format();
    let from = profile(contents.mode, own, contents.icc_profile.as_deref().map(Vec::as_slice));
    let to = profile(ColorMode::Cmyk, fmt, destination);
    let render = |format| photocraft_compose::composite_to_surface_with_interrupt(contents, contents.bounds(), format, None, ctl).ok();
    if from.same_bytes(&to) {
        return render(fmt);
    }
    let transform = Transform::new(&from, &to, Intent::RelativeColorimetric, true).ok()?;
    let sample = if fmt.sample.bits() > own.sample.bits() { fmt.sample } else { own.sample };
    convert(&render(PixelFormat { sample, ..own })?, fmt, &transform)
}

/// The profile of pixels in `fmt` of a document in `mode`: its embedded `icc` when that is a profile of the mode, else
/// linear light for 32-bit RGB and gray, else the mode's default.
fn profile(mode: ColorMode, fmt: PixelFormat, icc: Option<&[u8]>) -> Profile {
    let space = match mode {
        ColorMode::Grayscale | ColorMode::Bitmap | ColorMode::Duotone => ColorSpace::Gray,
        ColorMode::Cmyk => ColorSpace::Cmyk,
        ColorMode::Lab => ColorSpace::Lab,
        _ => ColorSpace::Rgb,
    };
    let embedded = icc.and_then(|bytes| Profile::parse(bytes).ok()).filter(|p| p.color_space == space);
    embedded.unwrap_or_else(|| match (fmt.mode, fmt.sample) {
        (ColorMode::Rgb, SampleType::F32) => craft_cms::Builtin::LinearSrgb.profile().clone(),
        (ColorMode::Grayscale, SampleType::F32) => craft_cms::builtin::linear_gray().clone(),
        _ => craft_cms::builtin::default_for(space).unwrap_or(craft_cms::Builtin::Srgb.profile()).clone(),
    })
}

/// `surface` through `transform` into `fmt`, its clear pixels all zeros: the transform gives transparent black an ink.
fn convert(surface: &Surface, fmt: PixelFormat, transform: &Transform) -> Option<Surface> {
    let from = surface.format();
    let stored = PixelFormat { sample: from.sample, ..fmt };
    let kind = match from.sample {
        SampleType::U8 => SampleKind::U8,
        SampleType::U16 => SampleKind::U16,
        SampleType::F32 => SampleKind::F32,
    };
    let mut out = Surface::new(stored);
    for (&coord, tile) in surface.tiles() {
        let source = tile.try_bytes().ok()?;
        let mut inks = vec![0u8; source.len() / from.bytes_per_pixel() * stored.bytes_per_pixel()];
        transform.convert_bytes_many(kind, vec![(&source[..], &mut inks[..])], from.channels(), stored.channels(), true).ok()?;
        out.tile_mut(coord).bytes_mut().copy_from_slice(&inks);
    }
    let mut out = if stored == fmt { out } else { out.convert(fmt) };
    clear_transparent_pixels(&mut out);
    out.prune();
    Some(out)
}

/// Zeroes the inks of every pixel with no opacity left.
fn clear_transparent_pixels(surface: &mut Surface) {
    let (pixel, alpha) = (surface.format().bytes_per_pixel(), surface.format().sample.bytes());
    let coords: Vec<_> = surface.tiles().map(|(&coord, _)| coord).collect();
    for coord in coords {
        for bytes in surface.tile_mut(coord).bytes_mut().chunks_exact_mut(pixel).filter(|p| p[pixel - alpha..].iter().all(|&b| b == 0)) {
            bytes.fill(0);
        }
    }
}
