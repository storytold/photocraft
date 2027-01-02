//! # photocraft-algo
//!
//! CPU image filters (Photoshop's Filter menu): blur, sharpen, noise,
//! pixelate, stylize and distort. Every filter is
//!
//! * **depth-agnostic**: works on normalized `f32` samples read from any
//!   [`Surface`] (8/16-bit integer or 32-bit float) in the surface's own
//!   colour model;
//! * **tile/region aware**: [`FilterParams::halo`] declares how far outside an
//!   output tile the filter reads, so results are identical whatever the
//!   tiling (distortions declare [`Halo::Bounds`] and read the whole
//!   reference area);
//! * **selection aware**: output is mixed with the original by the
//!   selection's coverage.
//!
//! [`apply`] runs a filter over an area, tile by tile (in parallel with
//! rayon on native targets; single-threaded on wasm).
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

#[cfg(test)]
mod add_noise_dither_tests;
#[cfg(test)]
mod add_noise_strength_tests;
pub mod art_history;
mod artistic;
#[cfg(test)]
mod artistic_colored_pencil_tests;
#[cfg(test)]
mod artistic_fresco_tests;
mod artistic_fx;
#[cfg(test)]
mod artistic_neon_glow_tests;
#[cfg(test)]
mod artistic_poster_edges_tests;
pub mod average;
mod blur;
mod blur2;
pub mod camera_raw;
pub mod channel_noise;
#[cfg(test)]
mod clouds_tiling_tests;
#[cfg(test)]
mod color_halftone_grid_origin_tests;
#[cfg(test)]
mod color_halftone_lab_tests;
#[cfg(test)]
mod color_halftone_transparent_edge_tests;
pub mod color_to_alpha;
pub mod content_aware;
pub mod convolution;
pub mod coverage;
mod denoise;
pub mod dff;
pub mod direct;
#[cfg(test)]
mod displace_stretch_alignment_tests;
#[cfg(test)]
mod displace_wrap_seam_tests;
mod distort;
mod distort2;
#[cfg(test)]
mod dust_and_scratches_window_tests;
#[cfg(test)]
mod emboss_height_tests;
pub mod erase;
pub mod exif;
pub mod faces;
#[cfg(test)]
mod facet_result_tests;
pub mod features;
#[cfg(test)]
mod filter_gallery_chalk_charcoal_tests;
#[cfg(test)]
mod filter_gallery_dark_strokes_tones_tests;
#[cfg(test)]
mod filter_gallery_diffuse_glow_tests;
#[cfg(test)]
mod filter_gallery_displacement_colors_tests;
#[cfg(test)]
mod filter_gallery_glass_tests;
#[cfg(test)]
mod filter_gallery_glass_textures_tests;
#[cfg(test)]
mod filter_gallery_mosaic_tiles_tests;
#[cfg(test)]
mod filter_gallery_note_paper_tests;
#[cfg(test)]
mod filter_gallery_ocean_ripple_magnitude_tests;
#[cfg(test)]
mod filter_gallery_reticulation_tests;
#[cfg(test)]
mod filter_gallery_sketch_tone_tests;
#[cfg(test)]
mod filter_gallery_sprayed_strokes_tests;
#[cfg(test)]
mod filter_gallery_stained_glass_cells_tests;
#[cfg(test)]
mod filter_gallery_stamp_tests;
#[cfg(test)]
mod filter_gallery_torn_edges_tests;
mod fxutil;
mod gallery;
pub mod hdr;
pub mod histogram;
#[cfg(test)]
mod hsb_hsl_hue_scale_tests;
mod image;
pub mod inpaint;
pub mod lcp;
pub mod lens;
#[cfg(test)]
mod lens_blur_iris_tests;
#[cfg(test)]
mod lens_blur_noise_tests;
mod lens_flare;
#[cfg(test)]
mod lens_flare_brightness_tests;
mod lens_flare_data;
pub mod liquify;
pub mod magnetic;
pub mod matting;
#[cfg(test)]
mod median_square_window_tests;
#[cfg(test)]
mod motion_blur_odd_distance_tests;
mod noise;
pub mod nonlocal;
#[cfg(test)]
mod ntsc_colors_result_tests;
mod oil;
mod other;
mod other2;
pub mod paint;
pub mod panorama;
mod par;
mod peel_frontier;
pub mod perspective;
mod photo_util;
mod pixelate;
pub mod poisson;
pub mod puppet;
pub mod pyramid;
pub mod quantize;
pub mod rank;
pub mod redeye;
mod relight;
pub mod remove;
mod render;
pub mod render2;
#[cfg(test)]
mod render2_flame_candle_tests;
#[cfg(test)]
mod render2_flame_direction_tests;
#[cfg(test)]
mod render2_flame_strength_tests;
#[cfg(test)]
mod render2_flame_various_angle_tests;
pub mod resample;
pub mod resize_noise;
pub mod retouch;
pub mod scale_axes;
pub mod scancrop;
#[cfg(test)]
mod scancrop_contrast_tests;
pub mod seam;
pub mod segment;
pub mod selection;
mod selection_blur;
pub mod separable;
mod shape_blur;
mod sharpen;
mod square_dilate;
pub mod stack;
mod stylize;
mod stylize2;
pub mod tone;
pub mod transform;
pub mod trap;
#[cfg(test)]
mod tree_crown_tests;
#[cfg(test)]
mod tree_tilt_tests;
pub mod vanishing;
pub mod vectorscope;
mod video;
pub mod warp;
pub mod wideangle;

pub use artistic::{GALLERY_CATEGORIES, GalleryEffect, GalleryFilter, GalleryParam, GalleryParamKind};
pub use distort::{MAX_WAVE_GENERATORS, twirl_point};
pub use image::{Edge, Image};
pub use params_ext::*;

mod params_ext;

use photocraft_color::ColorMode;
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde::{Deserialize, Serialize};

/// How far outside an output tile a filter reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Halo {
    /// A margin of this many pixels.
    Radius(i32),
    /// The whole reference bounds (distortions, radial blur).
    Bounds,
}

/// Radial blur method.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum RadialMethod {
    #[default]
    Spin,
    Zoom,
}

/// Sampling quality for radial blur. Draft and Good use stratified per-pixel jitter (coarse and
/// fine grain, respectively); Best uses dense uniform sampling for a smooth result.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum RadialQuality {
    /// Coarse stratified per-pixel sampling (4 samples per pixel), fast and visibly grainy.
    Draft,
    /// Finer stratified per-pixel sampling (16 samples per pixel) with a fine grain; the default.
    #[default]
    Good,
    /// Dense uniform sampling, up to 4096 intervals per pixel, for a smooth result.
    Best,
}

/// Noise distribution.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum Distribution {
    #[default]
    Uniform,
    Gaussian,
}

/// How pixels uncovered by a displacement are filled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum UndefinedAreas {
    #[default]
    Wrap,
    Repeat,
    Transparent,
}

/// Minimum / Maximum › Preserve: the shape the filter grows or shrinks by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum Preserve {
    /// A square of `2·radius + 1` pixels (keeps corners square).
    #[default]
    Squareness,
    /// A disc of `radius` pixels (rounds corners off evenly).
    Roundness,
}

/// Spherize mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum SpherizeMode {
    #[default]
    Normal,
    HorizontalOnly,
    VerticalOnly,
}

/// Wave shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum WaveType {
    #[default]
    Sine,
    Triangle,
    Square,
}

/// Ripple size.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum RippleSize {
    Small,
    #[default]
    Medium,
    Large,
}

/// Polar coordinates direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum PolarMode {
    #[default]
    RectangularToPolar,
    PolarToRectangular,
}

const fn default_strobe_flashes() -> u32 {
    4
}

/// A filter and its parameters, in Photoshop's dialog units (pixels,
/// percent, degrees, levels 0–255).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "filter", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum FilterParams {
    /// Mean colour over the selected area, retaining each pixel's alpha.
    Average,
    /// Radius = Gaussian standard deviation in pixels (0.1–1000).
    GaussianBlur {
        radius: f32,
    },
    /// Box of `2·radius + 1` pixels.
    BoxBlur {
        radius: f32,
    },
    MotionBlur {
        angle: f32,
        distance: f32,
    },
    /// Amount 1–100; centre as a fraction of the bounds (0.5, 0.5 = centre).
    RadialBlur {
        amount: f32,
        method: RadialMethod,
        #[serde(default)]
        quality: RadialQuality,
        center_x: f32,
        center_y: f32,
    },
    /// Radius px, threshold in levels.
    SurfaceBlur {
        radius: f32,
        threshold: f32,
    },
    /// Amount %, radius px, threshold levels.
    UnsharpMask {
        amount: f32,
        radius: f32,
        threshold: f32,
    },
    /// Unsharp Mask with the sampled Gaussian kernel at all radii, for Sharpen, Sharpen More,
    /// Sharpen Edges, and Preserve Details resampling. `UnsharpMask` uses measured weights at small radii (#32356).
    UnsharpMaskGaussian {
        amount: f32,
        radius: f32,
        threshold: f32,
    },
    /// Amount %, radius px, noise reduction % (basic: Gaussian unsharp). Zero amount or radius preserves the input.
    SmartSharpen {
        amount: f32,
        radius: f32,
        reduce_noise: f32,
    },
    HighPass {
        radius: f32,
    },
    /// Amount 0–400 %.
    AddNoise {
        amount: f32,
        distribution: Distribution,
        monochromatic: bool,
        seed: u32,
    },
    Median {
        radius: f32,
    },
    /// The kernel `Median` runs on a layer whose transparency is locked. Command results still say `Median`.
    MedianLocked {
        radius: f32,
    },
    DustAndScratches {
        radius: f32,
        threshold: f32,
    },
    /// Radius px; `preserve` is the dialog's Preserve (older params default to Squareness).
    Minimum {
        radius: f32,
        #[serde(default)]
        preserve: Preserve,
    },
    Maximum {
        radius: f32,
        #[serde(default)]
        preserve: Preserve,
    },
    Offset {
        horizontal: i32,
        vertical: i32,
        undefined: UndefinedAreas,
    },
    Mosaic {
        cell_size: f32,
    },
    /// Angle degrees, height px, amount %.
    Emboss {
        angle: f32,
        height: f32,
        amount: f32,
    },
    FindEdges,
    Solarize,
    Invert,
    Desaturate,
    /// Angle −999…999 degrees.
    Twirl {
        angle: f32,
    },
    /// Amount −100…100 %.
    Pinch {
        amount: f32,
    },
    /// Amount −100…100 %.
    Spherize {
        amount: f32,
        mode: SpherizeMode,
    },
    Wave {
        generators: u32,
        wavelength_min: f32,
        wavelength_max: f32,
        amplitude_min: f32,
        amplitude_max: f32,
        wave_type: WaveType,
        undefined: UndefinedAreas,
        seed: u32,
    },
    /// Amount −999…999 %.
    Ripple {
        amount: f32,
        size: RippleSize,
    },
    PolarCoordinates {
        mode: PolarMode,
    },

    // ---- Pixelate ----
    /// Max dot radius px (4–127); screen angles per channel in degrees.
    ColorHalftone {
        max_radius: f32,
        angles: [f32; 4],
    },
    /// Cell size px (3–300).
    Crystallize {
        cell_size: f32,
        seed: u32,
    },
    Facet,
    Fragment,
    Mezzotint {
        kind: MezzotintType,
        seed: u32,
    },
    /// Cell size px (3–300); `background` is straight sRGB RGBA.
    Pointillize {
        cell_size: f32,
        seed: u32,
        background: [f32; 4],
    },

    // ---- Stylize ----
    Diffuse {
        mode: DiffuseMode,
        seed: u32,
    },
    /// Size px (2–255), depth (1–255).
    Extrude {
        kind: ExtrudeType,
        size: f32,
        depth: f32,
        level_based: bool,
        solid_front: bool,
        mask_incomplete: bool,
        seed: u32,
    },
    /// Photoshop's Oil Paint units: stylization 0.1–10, cleanliness 0–10, scale 0.1–10,
    /// bristle detail 0–10, lighting angle degrees, shine 0–10.
    OilPaint {
        stylization: f32,
        cleanliness: f32,
        scale: f32,
        bristle_detail: f32,
        lighting: bool,
        angle: f32,
        shine: f32,
    },
    /// Tiles along the shorter side (1–99), max offset % (1–99).
    Tiles {
        count: u32,
        max_offset: f32,
        fill: TileFill,
        foreground: [f32; 4],
        background: [f32; 4],
        seed: u32,
    },
    /// Level 0–255; `upper` draws the line on the pixels at or below the level, otherwise on those at or above it.
    /// In 8 bits `upper` also draws it on pure white next to anything darker.
    TraceContour {
        level: f32,
        upper: bool,
    },
    Wind {
        method: WindMethod,
        from_right: bool,
        seed: u32,
    },

    // ---- Distort ----
    /// Scales in % (−999…999; 100 % = 128 px at full map contrast). The map is
    /// supplied by the caller (another document, layer or file).
    Displace {
        horizontal: f32,
        vertical: f32,
        stretch: bool,
        undefined: UndefinedAreas,
        #[serde(skip)]
        map: Option<std::sync::Arc<Image>>,
        /// Whether the map has 8-bit levels: its zero is then level 128, as in Photoshop, and
        /// deeper maps' is half, their exact mid-grey.
        #[serde(skip)]
        map_8bit: bool,
    },
    /// Curve points `[t, offset]`: t 0–1 top→bottom, offset −1…1 of half the height.
    Shear {
        points: Vec<[f32; 2]>,
        undefined: UndefinedAreas,
    },
    /// Amount −100…100, ridges 0–20.
    ZigZag {
        amount: f32,
        ridges: f32,
        style: ZigZagStyle,
    },

    // ---- Render ----
    /// Clouds (or Difference Clouds, which subtracts them from the pixels) between two straight
    /// sRGB RGBA colours; the cloud size follows the bounds.
    Clouds {
        seed: u32,
        difference: bool,
        foreground: [f32; 4],
        background: [f32; 4],
    },
    /// Variance 1–64, strength 1–64; colours straight sRGB RGBA.
    Fibers {
        variance: f32,
        strength: f32,
        seed: u32,
        foreground: [f32; 4],
        background: [f32; 4],
    },
    /// Brightness 10–300 %, centre as a fraction of the bounds.
    LensFlare {
        brightness: f32,
        center_x: f32,
        center_y: f32,
        lens: LensType,
    },
    /// Gloss/metallic/exposure/ambience −100…100; bump height 0–100.
    LightingEffects {
        lights: Vec<Light>,
        gloss: f32,
        metallic: f32,
        exposure: f32,
        ambience: f32,
        texture: TextureChannel,
        height: f32,
        white_is_high: bool,
    },
    /// Photographic relight: angle −180…180°, elevation 0…90°, intensity/ambient 0…100,
    /// warmth −100…100, softness 1…100. Intensity 0 is an identity copy.
    Relight {
        angle: f32,
        elevation: f32,
        intensity: f32,
        ambient: f32,
        warmth: f32,
        softness: f32,
    },

    // ---- Noise ----
    /// Strength 0–10, the rest 0–100 %.
    ReduceNoise {
        strength: f32,
        preserve_details: f32,
        reduce_color_noise: f32,
        sharpen_details: f32,
        remove_jpeg_artifact: bool,
    },

    // ---- Blur ----
    /// Radius 0.1–100 px, threshold 0.1–100 levels.
    SmartBlur {
        radius: f32,
        threshold: f32,
        quality: BlurQuality,
        mode: SmartBlurMode,
    },
    /// Iris radius 0–100 px, `blades` 3–8, curvature 0–100, rotation degrees;
    /// focal distance 0–255; specular brightness 0–100 / threshold 0–255; noise 0–100.
    LensBlur {
        radius: f32,
        blades: u32,
        curvature: f32,
        rotation: f32,
        depth: DepthSource,
        focal_distance: f32,
        invert_depth: bool,
        brightness: f32,
        threshold: f32,
        noise: f32,
        distribution: Distribution,
        monochromatic: bool,
        seed: u32,
        /// Depth for [`DepthSource::LayerMask`] and [`DepthSource::Channel`] (channel 0, document
        /// coordinates), supplied by the caller.
        #[serde(skip)]
        depth_map: Option<std::sync::Arc<Image>>,
    },
    /// Radius 5–1000 px.
    ShapeBlur {
        radius: f32,
        shape: BlurShape,
    },
    /// A custom shape's coverage kernel, resolved by the caller before rendering.
    CustomShapeBlur {
        radius: f32,
        #[serde(skip)]
        kernel: Option<std::sync::Arc<Image>>,
    },

    // ---- Blur Gallery ----
    /// Centre fractions, angle degrees, focus/transition as fractions of the bounds' shorter side.
    TiltShift {
        blur: f32,
        center_x: f32,
        center_y: f32,
        angle: f32,
        focus: f32,
        transition: f32,
    },
    IrisBlur {
        pins: Vec<IrisPin>,
    },
    FieldBlur {
        pins: Vec<FieldPin>,
    },
    SpinBlur {
        pins: Vec<SpinPin>,
    },
    PathBlur {
        paths: Vec<BlurPath>,
        /// 0–100 %: mix between the smooth streak (0) and separate strobe copies (100).
        #[serde(default)]
        strobe_strength: u32,
        /// 1–100: how many copies the strobe spreads from one end of the streak to the other.
        #[serde(default = "default_strobe_flashes")]
        strobe_flashes: u32,
    },

    // ---- Other ----
    /// Fixed 3×3 Blur kernel `[0 1 0; 1 4 1; 0 1 0] / 8`. Colour is weighted by alpha, unless the
    /// layer's transparency is locked: then alpha stays and empty neighbours are left out.
    Blur {
        transparency_locked: bool,
    },
    /// Fixed 3×3 Blur More kernel `[1 2 1; 2 2 2; 1 2 1] / 14`. Same alpha weighting as [`FilterParams::Blur`],
    /// measured only on 8-bit layers of RGB documents that have alpha and unlocked transparency: `apply` runs every
    /// other layer, and the fully opaque parts of a measured one, as the Custom convolution of the same kernel, as before.
    BlurMore {
        transparency_locked: bool,
    },
    /// 5×5 kernel (row-major, centre = index 12), divided by `scale`, plus `offset` levels.
    Custom {
        kernel: Vec<f32>,
        scale: f32,
        offset: f32,
    },
    HsbHsl {
        input: HsbModel,
        output: HsbModel,
    },
    /// Removes `color` (straight sRGB RGBA, alpha ignored) by unmixing it from every pixel into
    /// transparency (see [`color_to_alpha`]). Thresholds 0–1: opacities at or below
    /// `transparency_threshold` become 0, at or above `opacity_threshold` 1, linear in between.
    ColorToAlpha {
        color: [f32; 4],
        transparency_threshold: f32,
        opacity_threshold: f32,
    },

    /// Whole-owner native HDR local adaptation; existing document adjustment remains separate.
    HdrToning(tone::HdrToning),
    /// Independent native color/coverage order statistics.
    Percentile(rank::Params),
    /// Native channel-wise additive or signal-relative deterministic noise.
    ChannelNoise(channel_noise::Params),
    Convolution(convolution::Params),
    /// Coverage onto model-native neutral axes, producing opaque native pixels.
    AlphaToColor,
    /// Bounded native256-sample alpha transfer, piecewise-linear between samples.
    AlphaCurve {
        values: Vec<f32>,
    },
    /// Replace native coverage while preserving every native color channel, including HDR.
    SetAlpha {
        value: f32,
    },
    /// Clamp existing native alpha; colors remain unchanged.
    ClampAlpha {
        low: f32,
        high: f32,
    },
    /// Native strict > threshold on alpha; colors remain unchanged.
    ThresholdAlpha {
        value: f32,
    },
    /// Boundary-connected grayscale hole filling on each native channel or alpha only.
    FillHoles {
        connectivity: u8,
        alpha_only: bool,
    },

    // ---- Video ----
    /// Removes the even (or odd) lines and rebuilds them by interpolation (or duplication).
    DeInterlace {
        eliminate_even: bool,
        interpolate: bool,
    },
    NtscColors,
    /// Filter Gallery: a stack of gallery effects applied in order.
    FilterGallery {
        effects: Vec<GalleryEffect>,
    },
}

impl FilterParams {
    /// Whether a full-detail interactive frame can approximate only the low frequencies.
    pub fn supports_fast_preview(&self) -> bool {
        self.preview_blur_scale().is_some()
    }

    fn preview_blur_scale(&self) -> Option<i32> {
        match *self {
            Self::SmartSharpen { amount, radius, .. } if !sharpen::smart_is_identity(amount, radius) => sharpen::preview::scale(radius),
            _ => None,
        }
    }

    fn is_identity_smart_sharpen(&self) -> bool {
        matches!(*self, Self::SmartSharpen { amount, radius, .. } if sharpen::smart_is_identity(amount, radius))
    }

    /// Pixels read outside an output tile.
    pub fn halo(&self) -> Halo {
        let g = |sigma: f32| Halo::Radius(sharpen::blur_reach(sigma));
        match self {
            // Small Gaussian radii use the calibrated seven-tap kernel as well: its reach is
            // three pixels even when ceil(3 * radius) + 1 would be smaller.
            FilterParams::GaussianBlur { radius } | FilterParams::HighPass { radius } if (0.05..1.0).contains(radius) => Halo::Radius(3),
            FilterParams::GaussianBlur { radius } | FilterParams::HighPass { radius } => g(*radius),
            FilterParams::UnsharpMask { radius, .. } | FilterParams::UnsharpMaskGaussian { radius, .. } => Halo::Radius(sharpen::exact::halo(*radius)),
            FilterParams::SmartSharpen { .. } if self.is_identity_smart_sharpen() => Halo::Radius(0),
            FilterParams::SmartSharpen { radius, reduce_noise, .. } if sharpen::weak_edges::acts(*reduce_noise) => {
                Halo::Radius(sharpen::weak_edges::reach(*radius))
            }
            FilterParams::SmartSharpen { radius, .. } => g(*radius),
            FilterParams::BoxBlur { radius }
            | FilterParams::SurfaceBlur { radius, .. }
            | FilterParams::Median { radius }
            | FilterParams::MedianLocked { radius }
            | FilterParams::DustAndScratches { radius, .. }
            | FilterParams::Minimum { radius, .. }
            | FilterParams::Maximum { radius, .. } => Halo::Radius((radius.max(0.0).ceil() as i32).saturating_add(1)),
            FilterParams::MotionBlur { distance, .. } => Halo::Radius(((distance.abs() / 2.0).ceil() as i32).saturating_add(2)),
            FilterParams::Mosaic { cell_size } => Halo::Radius((cell_size.max(1.0).ceil() as i32).saturating_add(1)),
            FilterParams::Emboss { height, .. } => Halo::Radius((height.abs().ceil() as i32).saturating_add(2)),
            FilterParams::Blur { .. } | FilterParams::BlurMore { .. } | FilterParams::FindEdges => Halo::Radius(1),
            FilterParams::AddNoise { .. } | FilterParams::Solarize | FilterParams::Invert | FilterParams::Desaturate => Halo::Radius(0),
            FilterParams::Average
            | FilterParams::RadialBlur { .. }
            | FilterParams::Offset { .. }
            | FilterParams::Twirl { .. }
            | FilterParams::Pinch { .. }
            | FilterParams::Spherize { .. }
            | FilterParams::Wave { .. }
            | FilterParams::Ripple { .. }
            | FilterParams::PolarCoordinates { .. }
            | FilterParams::SetAlpha { .. }
            | FilterParams::AlphaCurve { .. }
            | FilterParams::AlphaToColor
            | FilterParams::ClampAlpha { .. }
            | FilterParams::ThresholdAlpha { .. }
            | FilterParams::FillHoles { .. }
            | FilterParams::HdrToning(_)
            | FilterParams::Percentile(_) => Halo::Bounds,
            FilterParams::ChannelNoise(_) => Halo::Bounds,
            FilterParams::Convolution(_) => Halo::Bounds,
            other => halo_ext(other),
        }
    }

    /// [`Self::halo`] using the document/selection bounds so filters whose reach
    /// depends on size (Relight's shading blur) request the neighbourhood they actually read.
    pub fn halo_for(&self, bounds: Rect) -> Halo {
        match self {
            FilterParams::Relight { intensity, softness, .. } if *intensity != 0.0 => Halo::Radius(relight::halo_radius(*softness, bounds)),
            _ => self.halo(),
        }
    }

    /// Whether the filter explicitly changes alpha coverage: it needs a layer
    /// that can hold transparency, so callers turn the Background into a normal layer first and
    /// refuse a layer whose transparency is locked instead of putting the old alpha back.
    pub fn makes_transparency(&self) -> bool {
        if let Self::ChannelNoise(params) = self {
            return params.amounts.last().is_some_and(|amount| *amount > 0.);
        }
        if let Self::Convolution(params) = self {
            return params.channels.last().copied().unwrap_or(false);
        }
        if let Self::Percentile(params) = self {
            return params.channels.as_ref().is_none_or(|channels| channels.last().copied().unwrap_or(false));
        }
        matches!(
            self,
            FilterParams::ColorToAlpha { .. }
                | FilterParams::SetAlpha { .. }
                | FilterParams::AlphaCurve { .. }
                | FilterParams::AlphaToColor
                | FilterParams::ClampAlpha { .. }
                | FilterParams::ThresholdAlpha { .. }
                | FilterParams::FillHoles { .. }
        )
    }

    /// Whether the filter moves pixels around the reference bounds (its
    /// output area is the bounds, not the layer's content grown by the halo).
    pub fn is_global(&self) -> bool {
        self.halo() == Halo::Bounds
    }

    /// Whether the filter renders new pixels without reading the layer's own (Fibers): it fills
    /// the reference bounds even where the layer is transparent, as Photoshop's does on an
    /// empty layer, while still reading no neighbourhood.
    pub fn renders_from_nothing(&self) -> bool {
        matches!(self, FilterParams::Fibers { .. } | FilterParams::Clouds { difference: false, .. })
    }

    /// Whether the filter places and sizes its grid by the canvas under a hard-edged rectangular
    /// selection, and by the selection's bounds under any other (Extrude, #29803). The caller judges the
    /// selection; see `sizes_by_canvas` for the filters that go by the canvas whatever the selection is.
    pub fn sizes_by_canvas_under_hard_rect(&self) -> bool {
        matches!(self, FilterParams::Extrude { .. })
    }

    /// Whether the filter places and sizes its pattern by the canvas even with a selection
    /// (Clouds, Fibers), moves the whole canvas under it (Offset, #31289), limits its working
    /// area to the canvas (Average), or compares a pixel with neighbours past the selection's edge
    /// (Trace Contour, #32265). The output area is still clipped to the selection; Average also
    /// weights its mean by that coverage.
    pub fn sizes_by_canvas(&self) -> bool {
        matches!(
            self,
            FilterParams::Clouds { .. }
                | FilterParams::Fibers { .. }
                | FilterParams::SetAlpha { .. }
                | FilterParams::AlphaCurve { .. }
                | FilterParams::AlphaToColor
                | FilterParams::ClampAlpha { .. }
                | FilterParams::ThresholdAlpha { .. }
                | FilterParams::FillHoles { .. }
                | FilterParams::HdrToning(_)
                | FilterParams::Percentile(_)
                | FilterParams::ChannelNoise(_)
                | FilterParams::Convolution(_)
                | FilterParams::Average
                | FilterParams::Offset { .. }
                | FilterParams::TraceContour { .. }
        )
    }

    /// Human-readable name.
    pub fn label(&self) -> &'static str {
        match self {
            FilterParams::Average => "Average",
            FilterParams::GaussianBlur { .. } => "Gaussian Blur",
            FilterParams::BoxBlur { .. } => "Box Blur",
            FilterParams::MotionBlur { .. } => "Motion Blur",
            FilterParams::RadialBlur { .. } => "Radial Blur",
            FilterParams::SurfaceBlur { .. } => "Surface Blur",
            FilterParams::UnsharpMask { .. } | FilterParams::UnsharpMaskGaussian { .. } => "Unsharp Mask",
            FilterParams::SmartSharpen { .. } => "Smart Sharpen",
            FilterParams::HighPass { .. } => "High Pass",
            FilterParams::AddNoise { .. } => "Add Noise",
            FilterParams::Median { .. } | FilterParams::MedianLocked { .. } => "Median",
            FilterParams::DustAndScratches { .. } => "Dust & Scratches",
            FilterParams::Minimum { .. } => "Minimum",
            FilterParams::Maximum { .. } => "Maximum",
            FilterParams::Offset { .. } => "Offset",
            FilterParams::Mosaic { .. } => "Mosaic",
            FilterParams::Emboss { .. } => "Emboss",
            FilterParams::FindEdges => "Find Edges",
            FilterParams::Solarize => "Solarize",
            FilterParams::Invert => "Invert",
            FilterParams::Desaturate => "Desaturate",
            FilterParams::Twirl { .. } => "Twirl",
            FilterParams::Pinch { .. } => "Pinch",
            FilterParams::Spherize { .. } => "Spherize",
            FilterParams::Wave { .. } => "Wave",
            FilterParams::Ripple { .. } => "Ripple",
            FilterParams::PolarCoordinates { .. } => "Polar Coordinates",
            FilterParams::ColorHalftone { .. } => "Color Halftone",
            FilterParams::Crystallize { .. } => "Crystallize",
            FilterParams::Facet => "Facet",
            FilterParams::Fragment => "Fragment",
            FilterParams::Mezzotint { .. } => "Mezzotint",
            FilterParams::Pointillize { .. } => "Pointillize",
            FilterParams::Diffuse { .. } => "Diffuse",
            FilterParams::Extrude { .. } => "Extrude",
            FilterParams::OilPaint { .. } => "Oil Paint",
            FilterParams::Tiles { .. } => "Tiles",
            FilterParams::TraceContour { .. } => "Trace Contour",
            FilterParams::Wind { .. } => "Wind",
            FilterParams::Displace { .. } => "Displace",
            FilterParams::Shear { .. } => "Shear",
            FilterParams::ZigZag { .. } => "ZigZag",
            FilterParams::Clouds { difference: false, .. } => "Clouds",
            FilterParams::Clouds { difference: true, .. } => "Difference Clouds",
            FilterParams::Fibers { .. } => "Fibers",
            FilterParams::LensFlare { .. } => "Lens Flare",
            FilterParams::LightingEffects { .. } => "Lighting Effects",
            FilterParams::Relight { .. } => "Relight",
            FilterParams::ReduceNoise { .. } => "Reduce Noise",
            FilterParams::SmartBlur { .. } => "Smart Blur",
            FilterParams::LensBlur { .. } => "Lens Blur",
            FilterParams::ShapeBlur { .. } | FilterParams::CustomShapeBlur { .. } => "Shape Blur",
            FilterParams::TiltShift { .. } => "Tilt-Shift",
            FilterParams::IrisBlur { .. } => "Iris Blur",
            FilterParams::FieldBlur { .. } => "Field Blur",
            FilterParams::SpinBlur { .. } => "Spin Blur",
            FilterParams::PathBlur { .. } => "Path Blur",
            FilterParams::Blur { .. } => "Blur",
            FilterParams::BlurMore { .. } => "Blur More",
            FilterParams::Custom { .. } => "Custom",
            FilterParams::HsbHsl { .. } => "HSB/HSL",
            FilterParams::ColorToAlpha { .. } => "Color to Alpha",
            FilterParams::HdrToning(_) => "HDR Toning",
            FilterParams::Percentile(_) => "Percentile",
            FilterParams::ChannelNoise(_) => "Channel Noise",
            FilterParams::Convolution(_) => "Convolution",
            FilterParams::AlphaToColor => "Alpha to Color",
            FilterParams::AlphaCurve { .. } => "Alpha Curve",
            FilterParams::SetAlpha { .. } => "Set Alpha",
            FilterParams::ClampAlpha { .. } => "Clamp Alpha",
            FilterParams::ThresholdAlpha { .. } => "Threshold Alpha",
            FilterParams::FillHoles { .. } => "Fill Holes",
            FilterParams::DeInterlace { .. } => "De-Interlace",
            FilterParams::NtscColors => "NTSC Colors",
            FilterParams::FilterGallery { effects } => match effects.as_slice() {
                [one] => one.filter.name(),
                _ => "Filter Gallery",
            },
        }
    }
}

/// Halos of the second filter batch.
fn halo_ext(p: &FilterParams) -> Halo {
    let r = |v: f32| Halo::Radius((v.max(0.0).ceil() as i32).saturating_add(1));
    match p {
        FilterParams::ColorHalftone { max_radius, .. } => r(max_radius * 3.0),
        FilterParams::Crystallize { cell_size, .. } => r(cell_size.max(1.0) * 3.0),
        FilterParams::Pointillize { cell_size, .. } => r(cell_size.max(1.0) * 2.0),
        FilterParams::Facet => r(3.0),
        FilterParams::Fragment => r(4.0),
        FilterParams::Mezzotint { .. } | FilterParams::HsbHsl { .. } | FilterParams::ColorToAlpha { .. } | FilterParams::NtscColors => Halo::Radius(0),
        FilterParams::Diffuse { .. } => r(1.0),
        FilterParams::Extrude { kind: ExtrudeType::Blocks, .. } => Halo::Bounds,
        FilterParams::Extrude { size, .. } => r(size.clamp(2.0, 255.0) * 3.0 + 1.0),
        FilterParams::OilPaint { stylization, cleanliness, .. } => r(oil::reach(*stylization, *cleanliness)),
        FilterParams::Tiles { .. } => Halo::Bounds,
        FilterParams::TraceContour { .. } => r(1.0),
        FilterParams::Wind { method: WindMethod::Stagger, .. } => Halo::Bounds,
        FilterParams::Wind { method, .. } => r(stylize2::wind_reach(*method)),
        FilterParams::Displace { .. } | FilterParams::Shear { .. } | FilterParams::ZigZag { .. } | FilterParams::SpinBlur { .. } => Halo::Bounds,
        // Generators and per-pixel renders only need the bounds geometry (always in the context).
        FilterParams::Fibers { .. } | FilterParams::LensFlare { .. } | FilterParams::Clouds { .. } => Halo::Radius(0),
        FilterParams::LightingEffects { .. } => r(1.0),
        FilterParams::Relight { intensity, .. } if *intensity == 0.0 => Halo::Radius(0),
        FilterParams::Relight { .. } => Halo::Radius(relight::halo_radius_max()),
        FilterParams::ReduceNoise { .. } => r(denoise::reach()),
        // The kernels clamp the radius to 100 px: size the source window by what they use.
        FilterParams::SmartBlur { radius, .. } => r(radius.min(100.0)),
        FilterParams::LensBlur { radius, .. } => r(radius.min(100.0)),
        FilterParams::ShapeBlur { radius, .. } | FilterParams::CustomShapeBlur { radius, .. } => r(shape_blur::radius(*radius)),
        FilterParams::TiltShift { blur, .. } => r(gallery::reach(*blur)),
        FilterParams::IrisBlur { pins } => r(gallery::reach(pins.iter().map(|p| p.blur).fold(0.0, f32::max))),
        FilterParams::FieldBlur { pins } => r(gallery::disc_reach(pins.iter().map(|p| p.blur).fold(0.0, f32::max))),
        FilterParams::PathBlur { paths, .. } => r(paths.iter().map(|p| p.speed.abs()).fold(0.0, f32::max) / 2.0 + 1.0),
        FilterParams::Custom { .. } => r(2.0),
        // The farthest row Interpolation reads is three away; `r` adds one.
        FilterParams::DeInterlace { .. } => r(2.0),
        FilterParams::FilterGallery { effects } if artistic_fx::is_global(effects) => Halo::Bounds,
        FilterParams::FilterGallery { effects } => Halo::Radius(artistic_fx::reach(effects)),
        _ => Halo::Radius(0),
    }
}

/// Number of workers the current native filter pool can use (one on WebAssembly).
/// Callers admitting temporary filter work can bound live tile buffers with the same pool.
pub fn filter_worker_count() -> usize {
    par::threads()
}

/// Target byte allowance for retained native tile results in one filter group.
/// A group also holds at least one tile per worker; callers must account for that minimum.
pub const FILTER_RESULT_BUDGET: usize = RESULT_BUDGET;

/// Reduce Noise for `out`. `squared_chroma` squares the unfiltered share of the colour planes,
/// which was measured in 8-bit RGB only (#30179); every other mode and depth keeps the slider
/// fraction.
fn reduce_noise_in(params: &FilterParams, src: &Image, out: Rect, ctx: &Ctx, squared_chroma: bool) -> Vec<f32> {
    let FilterParams::ReduceNoise { strength, preserve_details, reduce_color_noise, sharpen_details, remove_jpeg_artifact } = params else {
        return src.crop(out);
    };
    denoise::reduce_noise(
        src,
        out,
        ctx,
        &denoise::DenoiseSpec {
            strength: *strength,
            preserve: *preserve_details,
            color: *reduce_color_noise,
            sharpen: *sharpen_details,
            jpeg: *remove_jpeg_artifact,
            squared_chroma,
        },
    )
}

/// Context a filter runs in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ctx {
    /// Reference area: distortions are centred on it and sample within it
    /// (Photoshop uses the selection bounds, else the canvas).
    pub bounds: Rect,
    /// Colour model of the samples (the last channel is alpha if `alpha`).
    pub mode: ColorMode,
    /// Whether the last channel is alpha.
    pub alpha: bool,
}

/// Lens Blur for one tile. The full-range noise scaling was measured only for 8-bit RGB
/// documents; every other mode and depth (16-bit, 32-bit, CMYK, Lab, Indexed, Multichannel, ...)
/// keeps the earlier, weaker scaling when `legacy_noise` is set.
fn lens_blur_kernel(params: &FilterParams, src: &Image, out: Rect, ctx: &Ctx, legacy_noise: bool) -> Vec<f32> {
    let FilterParams::LensBlur {
        radius,
        blades,
        curvature,
        rotation,
        depth,
        focal_distance,
        invert_depth,
        brightness,
        threshold,
        noise,
        distribution,
        monochromatic,
        seed,
        depth_map,
    } = params
    else {
        return Vec::new();
    };
    blur2::lens_blur(
        src,
        out,
        ctx,
        &blur2::LensSpec {
            radius: *radius,
            blades: *blades,
            curvature: *curvature,
            rotation: *rotation,
            depth: *depth,
            focal: *focal_distance,
            invert: *invert_depth,
            brightness: *brightness,
            threshold: *threshold,
            noise: *noise,
            distribution: *distribution,
            mono: *monochromatic,
            seed: *seed,
            depth_map: depth_map.as_deref(),
            legacy_noise,
        },
    )
}

/// Runs `f` on a single colour channel. High Pass in 16-bit Lab keeps adding 0.5 to a and b
/// (#30324) and Add Noise in 8-bit RGB keeps its single-channel rounding (#27282).
pub fn with_one_channel<R>(f: impl FnOnce() -> R) -> R {
    sharpen::with_one_channel(f)
}

/// Runs `f`, a filter whose opacity the caller puts back afterwards (locked transparency, or an edit of colour channels
/// alone). Smart Sharpen then mixes a soft selection with its old opacity, so that the colours mix by the coverage alone
/// and an overshoot is not clipped before the mix (#32082). Other filters are not affected.
pub fn with_alpha_kept<R>(f: impl FnOnce() -> R) -> R {
    sharpen::with_alpha_kept(f)
}

/// Runs the filter kernel for `out` from `src` (which covers `out` grown by
/// the halo, or the bounds for global filters). Returns interleaved samples.
/// `ctx` has no sample depth, so High Pass adds 0.5 to a and b here also in 16-bit Lab, which the
/// `apply` functions correct except inside [`with_one_channel`]. Emboss likewise assumes 32-bit float
/// (centre `0.5`); the tile code passes the real depth. Color Halftone
/// takes all of `src.rect` as layer pixels for its samples and nearest-visible-pixel search.
pub fn kernel(params: &FilterParams, src: &Image, out: Rect, ctx: &Ctx) -> Vec<f32> {
    match params {
        FilterParams::Average => average::kernel(src, out, ctx),
        FilterParams::GaussianBlur { radius } => blur::gaussian(src, out, ctx, *radius),
        FilterParams::BoxBlur { radius } => blur::boxed(src, out, ctx, *radius),
        FilterParams::MotionBlur { angle, distance } => blur::motion(src, out, ctx, *angle, *distance),
        FilterParams::RadialBlur { amount, method, quality, center_x, center_y } => {
            blur::radial(src, out, ctx, *amount, *method, *quality, (*center_x, *center_y))
        }
        FilterParams::SurfaceBlur { radius, threshold } => blur::surface(src, out, ctx, *radius, *threshold),
        FilterParams::UnsharpMask { amount, radius, threshold } => sharpen::unsharp(src, out, ctx, *amount, *radius, *threshold),
        FilterParams::UnsharpMaskGaussian { amount, radius, threshold } => sharpen::unsharp_gaussian(src, out, ctx, *amount, *radius, *threshold),
        FilterParams::SmartSharpen { amount, radius, reduce_noise } => sharpen::smart(src, out, ctx, *amount, *radius, *reduce_noise),
        FilterParams::HighPass { radius } => sharpen::high_pass(src, out, ctx, *radius),
        FilterParams::AddNoise { amount, distribution, monochromatic, seed } => noise::add(src, out, ctx, *amount, *distribution, *monochromatic, *seed, false),
        FilterParams::Median { radius } => noise::median(src, out, *radius, None),
        FilterParams::MedianLocked { radius } => noise::median_locked(src, out, *radius, ctx.alpha),
        FilterParams::DustAndScratches { radius, threshold } => noise::median(src, out, *radius, Some((*threshold, ctx))),
        FilterParams::Minimum { radius, preserve } => min_max_ink(src, out, ctx, *radius, false, *preserve, None),
        FilterParams::Maximum { radius, preserve } => min_max_ink(src, out, ctx, *radius, true, *preserve, None),
        FilterParams::Offset { horizontal, vertical, undefined } => other::offset(src, out, ctx, *horizontal, *vertical, *undefined),
        FilterParams::Mosaic { cell_size } => stylize::mosaic(src, out, ctx, *cell_size),
        FilterParams::Emboss { angle, height, amount } => stylize::emboss(src, out, ctx, *angle, *height, *amount, photocraft_color::SampleType::F32),
        FilterParams::FindEdges => stylize::find_edges(src, out, ctx),
        FilterParams::Solarize => stylize::solarize(src, out, ctx),
        FilterParams::Invert => stylize::per_pixel(src, out, ctx, |v| 1.0 - v),
        FilterParams::Desaturate => stylize::desaturate(src, out, ctx),
        FilterParams::Twirl { angle } => distort::twirl(src, out, ctx, *angle),
        FilterParams::Pinch { amount } => distort::pinch(src, out, ctx, *amount),
        FilterParams::Spherize { amount, mode } => distort::spherize(src, out, ctx, *amount, *mode),
        FilterParams::Wave { generators, wavelength_min, wavelength_max, amplitude_min, amplitude_max, wave_type, undefined, seed } => distort::wave(
            src,
            out,
            ctx,
            distort::WaveSpec {
                generators: *generators,
                wavelength: (*wavelength_min, *wavelength_max),
                amplitude: (*amplitude_min, *amplitude_max),
                wave_type: *wave_type,
                undefined: *undefined,
                seed: *seed,
            },
        ),
        FilterParams::Ripple { amount, size } => distort::ripple(src, out, ctx, *amount, *size),
        FilterParams::PolarCoordinates { mode } => distort::polar(src, out, ctx, *mode),
        FilterParams::ColorHalftone { max_radius, angles } => pixelate::color_halftone(src, out, ctx, src.rect, *max_radius, *angles),
        FilterParams::Crystallize { cell_size, seed } => pixelate::crystallize(src, out, ctx, *cell_size, *seed),
        FilterParams::Facet => pixelate::facet(src, out, ctx),
        FilterParams::Fragment => pixelate::fragment(src, out, ctx),
        FilterParams::Mezzotint { kind, seed } => pixelate::mezzotint(src, out, ctx, *kind, *seed),
        FilterParams::Pointillize { cell_size, seed, background } => pixelate::pointillize(src, out, ctx, *cell_size, *seed, *background),
        FilterParams::Diffuse { mode, seed } => stylize2::diffuse(src, out, ctx, *mode, *seed),
        FilterParams::Extrude { kind, size, depth, level_based, solid_front, mask_incomplete, seed } => {
            stylize2::extrude(src, out, ctx, &stylize2::ExtrudeSpec::new(*kind, *size, *depth, *level_based, *solid_front, *mask_incomplete, ctx.bounds, *seed))
        }
        FilterParams::OilPaint { stylization, cleanliness, scale, bristle_detail, lighting, angle, shine } => oil::oil_paint(
            src,
            out,
            ctx,
            &oil::OilSpec {
                stylization: *stylization,
                cleanliness: *cleanliness,
                scale: *scale,
                bristle_detail: *bristle_detail,
                lighting: *lighting,
                angle: *angle,
                shine: *shine,
            },
        ),
        FilterParams::Tiles { count, max_offset, fill, foreground, background, seed } => {
            stylize2::tiles(src, out, ctx, *count, *max_offset, *fill, (*foreground, *background), *seed)
        }
        // Only `apply_tiled_with_impl` knows the bit depth; here 16 bits is assumed.
        FilterParams::TraceContour { level, upper } => stylize2::trace_contour(src, out, ctx, *level, *upper, photocraft_color::SampleType::U16),
        FilterParams::Wind { method, from_right, seed } => stylize2::wind(src, out, ctx, *method, *from_right, *seed),
        FilterParams::Displace { horizontal, vertical, stretch, undefined, map, map_8bit } => {
            distort2::displace(src, out, ctx, (*horizontal, *vertical), *stretch, *undefined, map.as_deref().map(|m| (m, *map_8bit)))
        }
        FilterParams::Shear { points, undefined } => distort2::shear(src, out, ctx, points, *undefined),
        FilterParams::ZigZag { amount, ridges, style } => distort2::zigzag(src, out, ctx, *amount, *ridges, *style),
        FilterParams::Clouds { seed, difference, foreground, background } => render::clouds(src, out, ctx, *seed, *difference, (*foreground, *background)),
        FilterParams::Fibers { variance, strength, seed, foreground, background } => {
            render::fibers(src, out, ctx, *variance, *strength, *seed, (*foreground, *background))
        }
        FilterParams::LensFlare { brightness, center_x, center_y, lens } => lens_flare::lens_flare(src, out, ctx, *brightness, (*center_x, *center_y), *lens),
        FilterParams::LightingEffects { lights, gloss, metallic, exposure, ambience, texture, height, white_is_high } => render::lighting(
            src,
            out,
            ctx,
            &render::LightingSpec {
                lights,
                gloss: *gloss,
                metallic: *metallic,
                exposure: *exposure,
                ambience: *ambience,
                texture: *texture,
                height: *height,
                white_is_high: *white_is_high,
            },
        ),
        FilterParams::Relight { angle, elevation, intensity, ambient, warmth, softness } => relight::relight(
            src,
            out,
            ctx,
            relight::Params { angle: *angle, elevation: *elevation, intensity: *intensity, ambient: *ambient, warmth: *warmth, softness: *softness },
        ),
        // A kernel is told no sample depth: only `apply` knows the 8-bit RGB case ([`reduce_noise_in`]).
        FilterParams::ReduceNoise { .. } => reduce_noise_in(params, src, out, ctx, false),
        FilterParams::SmartBlur { radius, threshold, quality, mode } => blur2::smart_blur(src, out, ctx, *radius, *threshold, *quality, *mode),
        // The context carries neither the sample depth nor the document's mode, so a direct call
        // keeps the earlier noise scaling that is right for every depth; `apply_tiled_with_impl`
        // picks the full scaling for 8-bit RGB documents.
        FilterParams::LensBlur { .. } => lens_blur_kernel(params, src, out, ctx, true),
        FilterParams::ShapeBlur { radius, shape } => blur2::shape_blur(src, out, ctx, *radius, *shape),
        FilterParams::CustomShapeBlur { radius, kernel } => kernel
            .as_ref()
            .and_then(|mask| shape_blur::Prepared::custom(*radius, mask, &photocraft_raster::Interrupt::NONE))
            .map_or_else(Vec::new, |prepared| prepared.run(src, out, ctx)),
        FilterParams::TiltShift { blur, center_x, center_y, angle, focus, transition } => {
            gallery::tilt_shift(src, out, ctx, *blur, (*center_x, *center_y), *angle, *focus, *transition)
        }
        FilterParams::IrisBlur { pins } => gallery::iris(src, out, ctx, pins),
        FilterParams::FieldBlur { pins } => gallery::field(src, out, ctx, pins),
        FilterParams::SpinBlur { pins } => gallery::spin(src, out, ctx, pins),
        FilterParams::PathBlur { paths, strobe_strength, strobe_flashes } => gallery::path(src, out, ctx, paths, *strobe_strength, *strobe_flashes),
        FilterParams::Blur { transparency_locked } => other2::blur_kernel(src, out, ctx, *transparency_locked),
        FilterParams::BlurMore { transparency_locked } => other2::blur_more_kernel(src, out, ctx, *transparency_locked),
        FilterParams::Custom { kernel, scale, offset } => other2::custom(src, out, ctx, kernel, *scale, *offset),
        FilterParams::HsbHsl { input, output } => other2::hsb_hsl(src, out, ctx, *input, *output, photocraft_color::SampleType::F32),
        FilterParams::HdrToning(options) => tone::checked_hdr::run_image(src, out, ctx, options),
        FilterParams::Percentile(options) => rank::run_image(src, out, ctx, options),
        FilterParams::ChannelNoise(options) => channel_noise::run_image(src, out, ctx, options),
        FilterParams::Convolution(options) => convolution::run_image(src, out, ctx, options),
        FilterParams::AlphaToColor => coverage::run_image(src, out, ctx, coverage::Operation::AlphaToColor),
        FilterParams::AlphaCurve { values } => coverage::run_image(src, out, ctx, coverage::Operation::AlphaCurve(values)),
        FilterParams::SetAlpha { value } => coverage::run_image(src, out, ctx, coverage::Operation::SetAlpha(*value)),
        FilterParams::ClampAlpha { low, high } => coverage::run_image(src, out, ctx, coverage::Operation::ClampAlpha { low: *low, high: *high }),
        FilterParams::ThresholdAlpha { value } => coverage::run_image(src, out, ctx, coverage::Operation::ThresholdAlpha(*value)),
        FilterParams::FillHoles { connectivity, alpha_only } => {
            coverage::run_image(src, out, ctx, coverage::Operation::FillHoles { connectivity: *connectivity, alpha_only: *alpha_only })
        }
        FilterParams::ColorToAlpha { color, transparency_threshold, opacity_threshold } => {
            color_to_alpha::color_to_alpha(src, out, ctx, *color, *transparency_threshold, *opacity_threshold)
        }
        FilterParams::DeInterlace { eliminate_even, interpolate } => video::deinterlace(src, out, ctx, *eliminate_even, *interpolate),
        FilterParams::NtscColors => video::ntsc(src, out, ctx),
        FilterParams::FilterGallery { effects } => artistic_fx::run(effects, src, out, ctx),
    }
}

/// Minimum / Maximum in the document's polarity. CMYK samples are ink, so there Maximum spreads
/// paper white and Minimum spreads ink (as Photoshop does): the colour channels run inverted.
///
/// On a layer with transparency only the pixels that are not fully transparent count for the
/// colour, and the opacity goes the other way: Minimum grows the opaque area and Maximum shrinks
/// it (#30886, #30771).
///
/// In 32-bit documents Minimum uses the square for Roundness too, with radius rounded half up and
/// at least 1 (#30890).
fn min_max_ink(src: &Image, out: Rect, ctx: &Ctx, radius: f32, max: bool, preserve: Preserve, sample: Option<photocraft_color::SampleType>) -> Vec<f32> {
    let (radius, preserve) = if !max && preserve == Preserve::Roundness && sample == Some(photocraft_color::SampleType::F32) {
        (radius.max(1.0), Preserve::Squareness)
    } else {
        (radius, preserve)
    };
    let n = src.ch.max(1);
    let cc = if ctx.alpha { n - 1 } else { n };
    let ink = fxutil::subtractive(ctx);
    let transparent = ctx.alpha && src.data.chunks_exact(n).any(|px| px[cc] < 1.0);
    if !ink && !transparent {
        return other::min_max_preserve(src, out, radius, max, preserve);
    }
    let flip = |colour: &mut [f32]| colour.iter_mut().for_each(|v| *v = 1.0 - *v);
    // A value that no pixel in reach can lose to.
    let never = if max { f32::MIN } else { f32::MAX };
    let mut turned = src.clone();
    for px in turned.data.chunks_exact_mut(n) {
        if ink {
            flip(&mut px[..cc]);
        }
        if transparent {
            if px[cc] <= 0.0 {
                px[..cc].fill(never);
            }
            px[cc] = -px[cc];
        }
    }
    let mut res = other::min_max_preserve(&turned, out, radius, max, preserve);
    let width = out.width().max(1) as usize;
    for (i, px) in res.chunks_exact_mut(n).enumerate() {
        if ink {
            flip(&mut px[..cc]);
        }
        if transparent {
            px[cc] = -px[cc];
            let (x, y) = (out.x0 + (i % width) as i32, out.y0 + (i / width) as i32);
            // A pixel that was transparent and still is keeps its own colour: maybe none counted.
            if px[cc] <= 0.0 && src.get(x, y, cc) <= 0.0 {
                px.iter_mut().enumerate().for_each(|(c, v)| *v = src.get(x, y, c));
            }
        }
    }
    res
}

/// Output tile size used by [`apply`].
pub const TILE: i32 = 256;

/// The area a filter writes for a layer whose pixels cover `content`:
/// global filters and renders that ignore the layer's pixels (Fibers) write the reference
/// bounds; others the content grown by the halo (blurs spread into transparent areas).
/// Clipped to the selection's bounds when there is one.
pub fn output_area(params: &FilterParams, content: Rect, bounds: Rect, selection_bounds: Option<Rect>) -> Rect {
    let mut area = match params.halo_for(bounds) {
        Halo::Bounds => bounds,
        Halo::Radius(_) if params.renders_from_nothing() => bounds,
        Halo::Radius(r) => {
            if content.is_empty() {
                Rect::EMPTY
            } else {
                content.inflate(r)
            }
        }
    };
    if let Some(sb) = selection_bounds {
        area = area.intersect(&sb);
    }
    area
}

/// Applies a filter to `area` of `surface`, mixing with the original by the
/// selection coverage (channel 0 of `selection`); Dust & Scratches takes any coverage as full.
/// Returns the new surface.
pub fn apply(surface: &Surface, params: &FilterParams, area: Rect, bounds: Rect, selection: Option<&Surface>) -> Surface {
    apply_tiled(surface, params, area, bounds, selection, surface_auto_tile(surface, params, bounds), None)
}

/// [`apply`] for a layer in a document: neighbourhood filters repeat the edge pixels of `extent`
/// (the canvas plus any off-canvas pixels the layer has) instead of reading transparency beyond
/// it, and the output is clipped to `extent`, as Photoshop does at the canvas edge. Field Blur repeats no pixel: it averages
/// the part of its disc that lies in `extent` (#29871).
/// Color Halftone, on a layer with alpha, reads only pixels within `extent` to size its dots, and
/// clamps its samples to the bounds of the layer's visible pixels, so invisible pixels that widen
/// `extent` never change the result.
pub fn apply_in(surface: &Surface, params: &FilterParams, area: Rect, bounds: Rect, selection: Option<&Surface>, extent: Rect) -> Surface {
    apply_tiled(surface, params, area.intersect(&extent), bounds, selection, surface_auto_tile(surface, params, bounds), Some(extent))
}

/// [`apply_in`] that can be cancelled (checked before each tile) and reports progress per tile
/// group. `None` when cancelled, or when a checked filter rejects geometry/allocation;
/// the input surface is never modified.
pub fn apply_in_with(
    surface: &Surface,
    params: &FilterParams,
    area: Rect,
    bounds: Rect,
    selection: Option<&Surface>,
    extent: Rect,
    ctl: &photocraft_raster::Interrupt,
) -> Option<Surface> {
    try_apply_in_with(surface, params, area, bounds, selection, extent, ctl).ok()
}

/// A checked native kernel's original failure, or failure of a legacy tiled kernel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApplyError {
    Cancelled,
    Native(coverage::Error),
    Hdr(tone::checked_hdr::Error),
    WorkingData,
}

impl std::fmt::Display for ApplyError {
    /// Preserve the checked kernel's diagnostic instead of guessing why it produced no output.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => f.write_str("filter cancelled"),
            Self::Native(error) => error.fmt(f),
            Self::Hdr(error) => error.fmt(f),
            Self::WorkingData => f.write_str("the filter could not prepare its working data (not enough memory, or an unusable kernel)"),
        }
    }
}
impl std::error::Error for ApplyError {}

impl ApplyError {
    /// Classify cancellation independently of the selected native kernel's error type.
    pub fn is_cancelled(&self) -> bool {
        matches!(self, Self::Cancelled | Self::Native(coverage::Error::Cancelled) | Self::Hdr(tone::checked_hdr::Error::Cancelled))
    }
}

/// [`apply_in_with`] with specific checked-kernel diagnostics; compatibility APIs retain their optional result.
pub fn try_apply_in_with(
    surface: &Surface,
    params: &FilterParams,
    area: Rect,
    bounds: Rect,
    selection: Option<&Surface>,
    extent: Rect,
    ctl: &photocraft_raster::Interrupt,
) -> Result<Surface, ApplyError> {
    if ctl.cancelled() {
        return Err(ApplyError::Cancelled);
    }
    let area = area.intersect(&extent);
    if let Some(result) = checked_native_filter(surface, params, area, bounds, selection, Some(extent), ctl) {
        return result;
    }
    apply_tiled_with(surface, params, area, bounds, selection, surface_auto_tile(surface, params, bounds), Some(extent), ctl)
        .ok_or_else(|| if ctl.cancelled() { ApplyError::Cancelled } else { ApplyError::WorkingData })
}

/// [`try_apply_in_with`] for a filter run on a layer's own pixels: Average takes the mean of a CMYK or Lab layer's own
/// channels (#30049). A Smart Object's render keeps [`try_apply_in_with`], whose Average is the mean of the RGB conversion.
/// Every other filter runs as in [`try_apply_in_with`].
pub fn try_apply_native_in_with(
    surface: &Surface,
    params: &FilterParams,
    area: Rect,
    bounds: Rect,
    selection: Option<&Surface>,
    extent: Rect,
    ctl: &photocraft_raster::Interrupt,
) -> Result<Surface, ApplyError> {
    if !matches!(params, FilterParams::Average) {
        return try_apply_in_with(surface, params, area, bounds, selection, extent, ctl);
    }
    if ctl.cancelled() {
        return Err(ApplyError::Cancelled);
    }
    average::apply_native_preserving_alpha_with(surface, area.intersect(&extent), extent, selection, ctl).map_err(ApplyError::Native)
}

/// A temporary interactive frame, at full output resolution. Filters without a
/// low-frequency approximation use the same kernel as Apply.
pub fn try_apply_preview_in_with(
    surface: &Surface,
    params: &FilterParams,
    area: Rect,
    bounds: Rect,
    selection: Option<&Surface>,
    extent: Rect,
    ctl: &photocraft_raster::Interrupt,
) -> Result<Surface, ApplyError> {
    if !params.supports_fast_preview() {
        return try_apply_in_with(surface, params, area, bounds, selection, extent, ctl);
    }
    let tile = surface_auto_tile(surface, params, bounds);
    apply_tiled_with_impl(surface, params, area.intersect(&extent), bounds, selection, tile, Some(extent), ctl, ApplyQuality::FastPreview)
        .ok_or_else(|| if ctl.cancelled() { ApplyError::Cancelled } else { ApplyError::WorkingData })
}

/// Keep native error dispatch shared by diagnostic and legacy optional entry points.
fn checked_native_filter(
    surface: &Surface,
    params: &FilterParams,
    area: Rect,
    bounds: Rect,
    selection: Option<&Surface>,
    extent: Option<Rect>,
    ctl: &photocraft_raster::Interrupt,
) -> Option<Result<Surface, ApplyError>> {
    let domain = extent.unwrap_or(bounds);
    Some(match params {
        FilterParams::HdrToning(options) => tone::checked_hdr::apply_with(surface, options, area, domain, selection, ctl).map_err(ApplyError::Hdr),
        FilterParams::Percentile(options) => rank::apply_with(surface, options, area, domain, selection, ctl).map_err(ApplyError::Native),
        FilterParams::ChannelNoise(options) => channel_noise::apply_with(surface, options, area, domain, selection, ctl).map_err(ApplyError::Native),
        FilterParams::Convolution(options) => convolution::apply_with(surface, options, area, domain, selection, ctl).map_err(ApplyError::Native),
        FilterParams::Average => {
            // Without an owner extent, Average's whole-operation domain is the requested area.
            average::apply_preserving_alpha_with(surface, area, extent.unwrap_or(area), selection, ctl).map_err(ApplyError::Native)
        }
        _ => coverage::apply_with(surface, coverage_operation(params)?, area, domain, selection, ctl).map_err(ApplyError::Native),
    })
}

/// Results do not depend on the tiling, so wide-halo filters use bigger tiles to keep the
/// re-read margin (and its cost) below ~2× the tile area. The radius is input-derived, so the
/// halo arithmetic is done in `i64` and the result capped: an `i32::MAX` radius must not
/// overflow in debug builds, and must not produce a tile bigger than the hard cap.
fn auto_tile(params: &FilterParams, bounds: Rect) -> i32 {
    match params.halo_for(bounds) {
        // The radius is input-derived: widen to i64 before the arithmetic and cap the
        // conversion, so an i32::MAX radius cannot overflow (debug panic) and cannot make a
        // tile bigger than the hard cap below (131_072 = 2048 * 64, one tile row).
        Halo::Radius(r) => {
            let halo = ((2 * i64::from(r) + 63) / 64 * 64).min(131_072);
            TILE.max(halo as i32).min(2048)
        }
        Halo::Bounds => TILE,
    }
}

/// Samples one tile's source window may hold (see the check in [`apply_tiled_with_impl`]).
const WINDOW_SAMPLE_LIMIT: usize = 512 * 1024 * 1024;

/// The automatic tile of a run on `surface`: [`auto_tile`], narrowed for a Filter Gallery stack by [`fit_gallery_tile`]. Only
/// the entry points that choose the tile themselves use it; a tile a caller passes to [`apply_tiled`] is never changed.
fn surface_auto_tile(surface: &Surface, params: &FilterParams, bounds: Rect) -> i32 {
    fit_gallery_tile(params, bounds, surface.format().channels(), auto_tile(params, bounds))
}

/// The automatic `tile` of a Filter Gallery stack, narrowed so that its source window (the tile grown by the stack's reach on
/// every side, at `channels` plus the working samples per pixel) stays inside [`WINDOW_SAMPLE_LIMIT`]. A stack of wide Neon
/// Glows reaches further than a full 2048 px tile can carry. Any other filter, and a stack whose reach leaves no room, keeps
/// `tile`.
fn fit_gallery_tile(params: &FilterParams, bounds: Rect, channels: usize, tile: i32) -> i32 {
    if !matches!(params, FilterParams::FilterGallery { .. }) {
        return tile;
    }
    let Halo::Radius(reach) = params.halo_for(bounds) else { return tile };
    let per_pixel = channels.saturating_add(gallery_working_samples(params)).max(1) as u64;
    let side = (WINDOW_SAMPLE_LIMIT as u64 / per_pixel).isqrt();
    let room = side.saturating_sub(2 * u64::from(reach.max(0).unsigned_abs()));
    if room == 0 {
        return tile;
    }
    // Whole multiples of 32 px where there is room for one.
    let room = if room >= 32 { room / 32 * 32 } else { room };
    tile.min(room.min(i32::MAX as u64) as i32)
}

/// [`working_bytes`] for a run through [`apply_in`] / [`apply_in_with`]: they clip `area` to
/// `extent` before tiling, so admission counts only the tiles (and workers) the run really
/// processes, not the halo-inflated [`output_area`] around the canvas (#11493).
pub fn working_bytes_in(params: &FilterParams, area: Rect, bounds: Rect, channels: usize, extent: Rect) -> u64 {
    working_bytes(params, area.intersect(&extent), bounds, channels)
}

/// Conservative transient allocation estimate for filter admission. Output tiles remain in
/// the paged store; whole-image kernels must admit their float input before reading it.
pub fn working_bytes(params: &FilterParams, area: Rect, bounds: Rect, channels: usize) -> u64 {
    if area.is_empty() || params.is_identity_smart_sharpen() {
        return 0;
    }
    #[cfg(not(target_arch = "wasm32"))]
    let threads = rayon::current_num_threads().max(1) as u64;
    #[cfg(target_arch = "wasm32")]
    let threads = 1u64;
    if matches!(params, FilterParams::HighPass { .. })
        && let Some(boxes) = blur::box_widths(params)
    {
        // Wide High Pass streams bands. Charge the intermediate band, strip writeback and
        // worker line buffers, including repeated edges, instead of halo-expanded square tiles.
        let (w, h) = (u64::from(area.width()), u64::from(area.height()));
        let margin = boxes.iter().map(|width| (width / 2 * 2) as u64).sum::<u64>();
        let strip = blur::STRIP as u64;
        let pixel = (channels as u64).saturating_mul(4);
        let column = (2 * h + margin).saturating_mul(pixel);
        let band = w.min((RESULT_BUDGET as u64 / h.saturating_mul(pixel).max(1)).max(strip));
        let band_bytes = column.saturating_mul(w).min((RESULT_BUDGET as u64).max(column.saturating_mul(strip)));
        let horizontal = (band + margin).saturating_mul(3 * threads.min(h + margin));
        let vertical = (h + margin).saturating_mul(2 * band.min(strip * threads));
        return band_bytes.saturating_mul(3).saturating_add(horizontal.max(vertical).saturating_mul(pixel));
    }
    let tile = fit_gallery_tile(params, bounds, channels, auto_tile(params, bounds)).max(1) as u64;
    // Each worker holds one tile's windows at a time, so no more workers than tiles hold them
    // at once (a 24 MP image at a 1024 px tile has 24 tiles, fewer than 32 threads).
    let tiles = u64::from(area.width()).div_ceil(tile).saturating_mul(u64::from(area.height()).div_ceil(tile)).max(1);
    let threads = threads.min(tiles);
    let floats = (channels as u64).saturating_mul(4);
    // Result groups hold at most RESULT_BUDGET bytes of floats, and never more than the area.
    let base = area.size().area().saturating_mul(floats).min(RESULT_BUDGET as u64).saturating_mul(3);
    let windows = match window_halo(params, bounds) {
        Halo::Bounds => {
            base.saturating_add(global_source_bytes(params, area, bounds, channels)).saturating_add(gallery_cutout_bytes(params, area, bounds, tile, threads))
        }
        Halo::Radius(r) => {
            // Field Blur runs in row bands of one window each (gallery::Bands).
            let bands = match params {
                FilterParams::FieldBlur { .. } => gallery::Bands::plan(area, r, channels, gallery::BAND_BUDGET),
                _ => None,
            };
            if let Some(bands) = bands {
                base.saturating_add(bands.bytes)
            } else {
                let side = tile.saturating_add((r.max(0) as u64).saturating_mul(2));
                let window = side.saturating_mul(side);
                // Minimum and Maximum change a copy of the window (`min_max_ink`).
                let copies = if matches!(params, FilterParams::Minimum { .. } | FilterParams::Maximum { .. }) { 2 } else { 1 };
                let scratch = tile.saturating_mul(tile).saturating_mul(tile_buffers(params));
                // A Filter Gallery worker's working copy and planes cover its whole window, not only the tile.
                let working = window.saturating_mul((gallery_working_samples(params) as u64).saturating_mul(4));
                let worker = window.saturating_mul(copies).saturating_add(scratch).saturating_mul(floats).saturating_add(working);
                base.saturating_add(worker.saturating_mul(threads))
            }
        }
    };
    windows
        .saturating_add(shape_blur_bytes(params, bounds, tile, channels as u64, threads))
        .saturating_add(reduce_noise_bytes(params, tile, channels as u64, threads))
        .saturating_add(gallery_glass_bytes(params, area, bounds, tile, threads))
        .saturating_add(stagger_bytes(params, bounds, threads))
        .saturating_add(lens_flare_bytes(params, area, tile, threads))
        .max(relight::prepared_bytes(params, area, bounds, channels as u64))
}

/// What Wind's Stagger holds beyond the float windows: each active worker's brightness and
/// source-order buffers, one entry per column of the whole bounds (`stylize2::stagger::rows`).
fn stagger_bytes(params: &FilterParams, bounds: Rect, threads: u64) -> u64 {
    let FilterParams::Wind { method: WindMethod::Stagger, .. } = params else { return 0 };
    let entry = (std::mem::size_of::<i64>() + std::mem::size_of::<usize>()) as u64;
    u64::from(bounds.width()).saturating_mul(entry).saturating_mul(threads)
}

/// What Lens Flare holds beyond the float windows: per worker, four RGB light buffers of its output tile
/// (the light and the three levels it grows from between 200 and 300 %), whatever the surface's channel count.
fn lens_flare_bytes(params: &FilterParams, area: Rect, tile: u64, threads: u64) -> u64 {
    if !matches!(params, FilterParams::LensFlare { .. }) {
        return 0;
    }
    let pixels = tile.saturating_mul(tile).min(area.size().area());
    pixels.saturating_mul(4 * 3 * 4).saturating_mul(threads)
}

/// What the Glass effects of a Filter Gallery stack hold beside the working windows [`working_bytes`] counts: texture grids and
/// the shift of every pixel (see [`artistic_fx::glass_bytes`]). A stack with a Cutout or Dark Strokes runs the effects before
/// its last one over the whole image, which is the bounds and the area, as [`global_source_bytes`] counts it.
fn gallery_glass_bytes(params: &FilterParams, area: Rect, bounds: Rect, tile: u64, threads: u64) -> u64 {
    let FilterParams::FilterGallery { effects } = params else { return 0 };
    match params.halo_for(bounds) {
        Halo::Radius(r) => artistic_fx::glass_bytes(effects, None, tile.saturating_add((r.max(0) as u64).saturating_mul(2)), threads),
        Halo::Bounds => {
            let whole = bounds.union(&area);
            artistic_fx::glass_bytes(effects, Some((u64::from(whole.width()), u64::from(whole.height()))), tile, threads)
        }
    }
}

/// What a Filter Gallery stack with a Cutout or Dark Strokes works in beside its whole-image source (see
/// [`artistic_fx::Prepared`]): first the effects up to the last Cutout or Dark Strokes run over that whole
/// image, then each worker runs the effects after that last one over its own window. The two never overlap, so the larger one counts. A phase with no effects to run charges
/// nothing.
fn gallery_cutout_bytes(params: &FilterParams, area: Rect, bounds: Rect, tile: u64, threads: u64) -> u64 {
    let FilterParams::FilterGallery { effects } = params else { return 0 };
    let Some(last_global) = effects.iter().rposition(|e| matches!(e.filter, GalleryFilter::Cutout | GalleryFilter::DarkStrokes)) else { return 0 };
    let per_pixel = (gallery_working_samples(params) as u64).saturating_mul(4);
    let image = bounds.union(&area).size().area();
    let before = if last_global == 0 { 0 } else { image.saturating_mul(per_pixel) };
    let rest = effects.get(last_global.saturating_add(1)..).unwrap_or_default();
    let after = if rest.is_empty() {
        0
    } else {
        let side = tile.saturating_add((artistic_fx::reach(rest).max(0) as u64).saturating_mul(2));
        side.saturating_mul(side).min(image).saturating_mul(per_pixel).saturating_mul(threads)
    };
    before.max(after)
}

/// Tile-sized float buffers a radius filter's worker holds beside its source window. Shape Blur
/// holds one, its output tile (its other scratch is f64, counted by [`shape_blur_bytes`]); the
/// other kernels are allowed three (output plus intermediate passes).
fn tile_buffers(params: &FilterParams) -> u64 {
    if matches!(params, FilterParams::ShapeBlur { .. } | FilterParams::CustomShapeBlur { .. }) { 1 } else { 3 }
}

/// How far the window read for a tile goes past it: the halo, but for Smart Sharpen that of its blur alone, as Reduce Noise reads
/// the lines it looks at itself.
fn window_halo(params: &FilterParams, bounds: Rect) -> Halo {
    match params {
        FilterParams::SmartSharpen { radius, .. } => Halo::Radius(sharpen::blur_reach(*radius)),
        _ => params.halo_for(bounds),
    }
}

/// What Smart Sharpen's Reduce Noise holds beside the sharpened tile, in each worker ([`sharpen::weak_edges::bytes`]).
fn reduce_noise_bytes(params: &FilterParams, tile: u64, channels: u64, threads: u64) -> u64 {
    let FilterParams::SmartSharpen { radius, reduce_noise, .. } = params else { return 0 };
    if !sharpen::weak_edges::acts(*reduce_noise) {
        return 0;
    }
    sharpen::weak_edges::bytes(tile.min(2048), channels, *radius).saturating_mul(threads)
}

/// What Shape Blur holds beyond the float windows: each worker's f64 prefix sums over its
/// halo-expanded tile and its f64 row accumulator, and the kernel mask plus its prepared coverage
/// runs (at most [`shape_blur::max_spans`], 20 bytes each). A custom shape keeps its mask for the
/// whole run; a built-in one is drawn into a mask first, with one byte per pixel corner, and
/// holds the sums its runs read too: it has so few runs that all of it fits in the same allowance.
fn shape_blur_bytes(params: &FilterParams, bounds: Rect, tile: u64, channels: u64, threads: u64) -> u64 {
    let (FilterParams::ShapeBlur { .. } | FilterParams::CustomShapeBlur { .. }) = params else { return 0 };
    let Halo::Radius(r) = params.halo_for(bounds) else { return 0 };
    let side = tile.min(2048).saturating_add((r.max(0) as u64).saturating_mul(2)).saturating_add(1);
    let prefix = side.saturating_mul(side).saturating_add(tile.min(2048)).saturating_mul(channels).saturating_mul(8).saturating_mul(threads);
    let (size, mask) = match params {
        FilterParams::CustomShapeBlur { kernel: Some(mask), .. } => {
            ((mask.rect.width() as usize).max(mask.rect.height() as usize), (mask.data.len() as u64).saturating_mul(4))
        }
        FilterParams::ShapeBlur { radius, .. } => {
            let size = 2 * shape_blur::radius(*radius).ceil() as usize + 1;
            let (pixels, corners) = ((size as u64).saturating_mul(size as u64), (size as u64 + 1).saturating_mul(size as u64 + 1));
            (size, pixels.saturating_mul(4).saturating_add(corners))
        }
        _ => return prefix,
    };
    let spans = (shape_blur::max_spans(size) as u64).saturating_mul(20);
    prefix.saturating_add(mask).saturating_add(spans)
}

/// What [`global_source`] allocates for `area`: the bounds and the area as floats, or for
/// Displace the area grown by its map's reach (past the canvas, into a frame that takes in a
/// layer's pixels there), however far that frame extends. A Filter Gallery stack adds what its
/// preparation holds beside that source ([`artistic_fx::preparation_bytes`]).
fn global_source_bytes(params: &FilterParams, area: Rect, bounds: Rect, channels: usize) -> u64 {
    let source = bounds.union(&area);
    match params {
        FilterParams::Displace { horizontal, vertical, .. } => distort2::displace_source_bytes(area, (*horizontal, *vertical), channels),
        FilterParams::FilterGallery { effects } => source
            .size()
            .area()
            .saturating_mul((channels as u64).saturating_mul(4))
            .saturating_add(artistic_fx::preparation_bytes(effects, u64::from(source.width()), u64::from(source.height()))),
        _ => source.size().area().saturating_mul((channels as u64).saturating_mul(4)),
    }
}

/// The pixels a global filter reads for `area`: the bounds and the area, or for Displace the
/// pixels its map can reach.
pub(crate) fn global_source(surface: &Surface, params: &FilterParams, area: Rect, bounds: Rect) -> Image {
    match *params {
        FilterParams::Displace { horizontal, vertical, undefined, .. } => distort2::displace_source(surface, area, bounds, (horizontal, vertical), undefined),
        _ => Image::read(surface, bounds.union(&area)),
    }
}

/// [`apply`] / [`apply_in`] with an explicit tile size (tests use it to check tile independence).
/// Nonpositive tile sizes are treated as one pixel.
pub fn apply_tiled(
    surface: &Surface,
    params: &FilterParams,
    area: Rect,
    bounds: Rect,
    selection: Option<&Surface>,
    tile: i32,
    extent: Option<Rect>,
) -> Surface {
    // Preserve the input if a checked filter allocation cannot be completed.
    apply_tiled_with(surface, params, area, bounds, selection, tile, extent, &photocraft_raster::Interrupt::NONE).unwrap_or_else(|| surface.clone())
}

/// [`apply_tiled`] with cancellation (checked before each tile, so a cancel takes effect within
/// one tile's work) and progress (after each group of tiles). `None` when cancelled,
/// or when a checked filter rejects geometry or cannot allocate a tile.
#[allow(clippy::too_many_arguments)]
pub fn apply_tiled_with(
    surface: &Surface,
    params: &FilterParams,
    area: Rect,
    bounds: Rect,
    selection: Option<&Surface>,
    tile: i32,
    extent: Option<Rect>,
    ctl: &photocraft_raster::Interrupt,
) -> Option<Surface> {
    apply_tiled_with_impl(surface, params, area, bounds, selection, tile, extent, ctl, ApplyQuality::Exact)
}

#[derive(PartialEq, Eq)]
enum ApplyQuality {
    Reference,
    Exact,
    FastPreview,
}

/// Map native coverage filters once so the tiled dispatcher only handles their execution.
fn coverage_operation(params: &FilterParams) -> Option<coverage::Operation<'_>> {
    match params {
        FilterParams::AlphaToColor => Some(coverage::Operation::AlphaToColor),
        FilterParams::AlphaCurve { values } => Some(coverage::Operation::AlphaCurve(values)),
        FilterParams::SetAlpha { value } => Some(coverage::Operation::SetAlpha(*value)),
        FilterParams::ClampAlpha { low, high } => Some(coverage::Operation::ClampAlpha { low: *low, high: *high }),
        FilterParams::ThresholdAlpha { value } => Some(coverage::Operation::ThresholdAlpha(*value)),
        FilterParams::FillHoles { connectivity, alpha_only } => Some(coverage::Operation::FillHoles { connectivity: *connectivity, alpha_only: *alpha_only }),
        _ => None,
    }
}

/// Working-copy samples per pixel a Filter Gallery stack holds beside the source read: none for an
/// empty stack, which returns the cropped source.
fn gallery_working_samples(params: &FilterParams) -> usize {
    match params {
        FilterParams::FilterGallery { effects } if !effects.is_empty() => 12,
        _ => 0,
    }
}

/// Edge used by Extrude to drop incomplete cells; only scans `selection` when masking is on.
fn extrude_edge_bounds(params: &FilterParams, selection: Option<&Surface>, bounds: Rect) -> Rect {
    if matches!(params, FilterParams::Extrude { mask_incomplete: true, .. }) {
        selection.map(Surface::content_bounds).filter(|b| !b.is_empty()).map_or(bounds, |sb| sb.intersect(&bounds))
    } else {
        bounds
    }
}

#[allow(clippy::too_many_arguments)]
/// Dispatch checked whole-domain filters or bounded native tiles, publishing a result only after successful processing
/// and cancellation checks.
fn apply_tiled_with_impl(
    surface: &Surface,
    params: &FilterParams,
    area: Rect,
    bounds: Rect,
    selection: Option<&Surface>,
    tile: i32,
    extent: Option<Rect>,
    ctl: &photocraft_raster::Interrupt,
    quality: ApplyQuality,
) -> Option<Surface> {
    let prepare_fast_paths = quality != ApplyQuality::Reference;
    let preview_scale = if quality == ApplyQuality::FastPreview { params.preview_blur_scale() } else { None };
    // Every dispatch path needs a positive step, including Motion Blur's fallback.
    let tile = tile.max(1);
    if ctl.cancelled() {
        return None;
    }
    if params.is_identity_smart_sharpen() {
        ctl.progress(1.0);
        return Some(surface.clone());
    }
    if let FilterParams::UnsharpMask { amount, radius, threshold } | FilterParams::UnsharpMaskGaussian { amount, radius, threshold } = *params
        && (!sharpen::exact::valid_params(amount, radius, threshold)
            || !sharpen::exact::valid_area(area)
            || !sharpen::exact::valid_area(bounds)
            || extent.is_some_and(|e| !sharpen::exact::valid_area(e)))
    {
        return None;
    }
    if let Some(result) = checked_native_filter(surface, params, area, bounds, selection, extent, ctl) {
        return result.ok();
    }
    if area.is_empty() {
        return Some(surface.clone());
    }
    if matches!(params, FilterParams::Average) {
        return average::apply(surface, extent.map_or(area, |e| area.intersect(&e)), selection, ctl);
    }
    #[cfg(not(target_arch = "wasm32"))]
    if prepare_fast_paths && let Some(result) = sharpen::fft::apply(surface, params, area, selection, extent, ctl) {
        return result;
    }
    if prepare_fast_paths && let Some(result) = relight::prepared_apply(surface, params, area, bounds, selection, extent, ctl) {
        return result;
    }
    if let Some(boxes) = blur::box_widths(params) {
        return apply_box_blur(surface, params, area, extent, selection, &boxes, ctl);
    }
    let mut out = surface.clone();
    if let Some(result) = blur::motion_apply::apply(surface, params, area, bounds, selection, extent, tile, ctl) {
        return result;
    }
    if let Some(result) = gallery::apply_field_bands(gallery::Layer { surface, selection, extent }, params, area, bounds, ctl, gallery::BAND_BUDGET) {
        return result;
    }
    // The public tile override must not create a zero-step loop or an
    // unbounded scratch buffer for these checked filters. Automatic tiles are unchanged.
    let checked_sharpen = matches!(params, FilterParams::UnsharpMask { .. } | FilterParams::UnsharpMaskGaussian { .. } | FilterParams::SmartSharpen { .. });
    let tile =
        if checked_sharpen || matches!(params, FilterParams::ShapeBlur { .. } | FilterParams::CustomShapeBlur { .. }) { tile.clamp(1, 2048) } else { tile };
    let fmt = surface.format();
    let ctx = Ctx { bounds, mode: fmt.mode, alpha: fmt.alpha };
    let extrude_edge = extrude_edge_bounds(params, selection, bounds);
    let ab_mid = sharpen::lab_ab_mid(fmt.mode, fmt.sample);
    // Color Halftone's view of the layer, found once so every tile clamps to the same rectangle.
    let halftone_extent = pixelate::halftone_extent_for(params, surface, extent);
    // Read here, on the calling thread: the tiles below may run on other threads.
    let rgb_document = paint::in_rgb_document();
    // Blur More's alpha weighting was measured on transparent pixels of 8-bit layers in RGB
    // documents, with transparency unlocked. Everything else (a locked layer, one with no alpha,
    // another document mode or depth, and opaque neighbourhoods, see `blur_more_kernel_u8`) keeps
    // the Custom convolution it used to run.
    let unmeasured_blur_more = other2::unmeasured_blur_more(params, fmt, rgb_document);
    let params = unmeasured_blur_more.as_ref().unwrap_or(params);
    // Smart Sharpen's opacity is put back by the caller: the selection mixes the colours with the old opacity (see `with_alpha_kept`).
    let alpha_kept = alpha_kept_for(params, fmt.alpha);
    let dither_noise = rgb_document && fmt.mode == ColorMode::Rgb && fmt.sample == photocraft_color::SampleType::U8 && !sharpen::one_channel();
    // Prepare the immutable sample transforms once for all output tiles. If the
    // optional table allocation fails, use the existing sampler; only a real
    // cancellation returns None. Source reads keep their upstream semantics.
    let radial = match params {
        FilterParams::RadialBlur { amount, method, quality, center_x, center_y } if prepare_fast_paths => {
            blur::radial::Plan::for_area(bounds, *amount, *method, *quality, (*center_x, *center_y), area, ctl)
        }
        _ => None,
    };
    if ctl.cancelled() {
        return None;
    }
    let halo = match (window_halo(params, bounds), preview_scale) {
        (Halo::Radius(reach), Some(scale)) => Halo::Radius(reach.saturating_add(sharpen::preview::halo(scale))),
        (halo, _) => halo,
    };
    // Every windowed filter: a Filter Gallery stack sums its effects' reach, and a radius is
    // caller-supplied, so a short parameter set can ask for a huge source window per tile.
    if let Halo::Radius(reach) = halo {
        let (w, h) = (area.width().min(tile as u32) as usize, area.height().min(tile as u32) as usize);
        // A Filter Gallery applies every effect to one working window. Beside the source read (`channels`
        // samples per pixel) one effect holds the three-channel window plus its worst temporaries: two more
        // three-channel copies and a plane or gradient set, 12 samples per pixel however many effects there
        // are. An empty stack makes no working window (it returns the cropped source), so it is not charged.
        let per_pixel = fmt.channels().checked_add(gallery_working_samples(params))?;
        let read_samples = w.checked_add(2 * reach as usize)?.checked_mul(h.checked_add(2 * reach as usize)?)?.checked_mul(per_pixel)?;
        let tile_count = u64::from(area.width()).div_ceil(tile as u64).checked_mul(u64::from(area.height()).div_ceil(tile as u64))?;
        // Reject hostile source-window sizes before Image::read allocates them.
        // Ordinary filter parameters and automatic tiles fit these bounds.
        let too_many_tiles = checked_sharpen && tile_count > 1_048_576;
        if read_samples > WINDOW_SAMPLE_LIMIT || read_samples.checked_mul(std::mem::size_of::<f32>())? > isize::MAX as usize || too_many_tiles {
            return None;
        }
    }
    let shared = (halo == Halo::Bounds).then(|| global_source(surface, params, area, bounds));
    // A Filter Gallery stack with a Cutout traces the whole image once; tiles only fill it in.
    let gallery = match (params, &shared) {
        (FilterParams::FilterGallery { effects }, Some(src)) => artistic_fx::Prepared::new(effects, src, &ctx),
        _ => None,
    };
    if ctl.cancelled() {
        return None;
    }
    // Shape rasterization depends only on params, not on a tile's pixels.
    let shape = match params {
        FilterParams::CustomShapeBlur { radius, kernel } => {
            if ctl.cancelled() {
                return None;
            }
            let prepared = shape_blur::Prepared::custom(*radius, kernel.as_ref()?, ctl)?;
            Some(prepared)
        }
        FilterParams::ShapeBlur { radius, shape } => {
            if ctl.cancelled() {
                return None;
            }
            Some(shape_blur::Prepared::new(*radius, *shape))
        }
        _ => None,
    };
    let (step_x, step_y) = (tile, tile);
    #[cfg(not(target_arch = "wasm32"))]
    let sharpen = match (params, extent) {
        (FilterParams::SmartSharpen { amount, radius, .. }, Some(extent)) => {
            let exact_auto_tiles = quality == ApplyQuality::Exact && tile == auto_tile(params, bounds);
            sharpen::prepared::Prepared::new(surface, area, extent, *radius, preview_scale, exact_auto_tiles, ctl)
                .map(|plan| (plan, sharpen::smart_combine(*amount)))
        }
        _ => None,
    };
    #[cfg(not(target_arch = "wasm32"))]
    let (step_x, step_y) = sharpen.as_ref().map_or((step_x, step_y), |(plan, _)| plan.tile_size(tile));
    let tiles = output_tiles(area, step_x, step_y);
    // Tiles finished so far, for progress reported per tile (from any worker thread).
    let finished = std::sync::atomic::AtomicUsize::new(0);
    let total = tiles.len().max(1);
    enum TileData {
        Samples(Vec<f32>),
        Encoded(Vec<u8>),
    }
    // Cell filters become writeback-bound once their geometry is reused. Encode
    // on the tile workers; committing the group then only copies native bytes.
    let finish = |data: Vec<f32>| {
        if matches!(params, FilterParams::Crystallize { .. } | FilterParams::Pointillize { .. })
            && let Some(bytes) = pixelate::cells::encode(fmt, &data)
        {
            TileData::Encoded(bytes)
        } else {
            TileData::Samples(data)
        }
    };
    let run = |t: &Rect| -> (Rect, TileData) {
        // Cancelled: skip the remaining tiles of the group (the result is discarded).
        if ctl.cancelled() {
            return (*t, TileData::Samples(Vec::new()));
        }
        let tick = || {
            let n = finished.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            // The last few percent are the writes after each group.
            ctl.progress(0.98 * n as f32 / total as f32);
        };
        let prepared = match *params {
            #[cfg(not(target_arch = "wasm32"))]
            FilterParams::SmartSharpen { .. } => match &sharpen {
                Some((plan, combine)) => {
                    let Some(tile) = plan.render(surface, *t, ctl, combine) else {
                        return (*t, TileData::Samples(Vec::new()));
                    };
                    Some(tile)
                }
                None => None,
            },
            FilterParams::Crystallize { cell_size, seed } => pixelate::cells::tile(surface, *t, &ctx, cell_size, seed, None, extent),
            FilterParams::Pointillize { cell_size, seed, background } => pixelate::cells::tile(surface, *t, &ctx, cell_size, seed, Some(background), extent),
            _ => None,
        };
        // Smart Sharpen's Reduce Noise looks at the picture around the tile, whichever way the tile was sharpened. What `window`
        // has of it is not read again; `false` when it would hold too much.
        let hold_back = |data: &mut [f32], window: &Image| {
            let FilterParams::SmartSharpen { amount, radius, reduce_noise } = *params else { return true };
            if !sharpen::weak_edges::acts(reduce_noise) || sharpen::smart_is_identity(amount, radius) {
                return true;
            }
            let layer = sharpen::weak_edges::Pixels::Layer(surface, extent, Some(window));
            let settings = sharpen::weak_edges::Settings { amount, radius, noise: reduce_noise };
            sharpen::weak_edges::hold_back(data, &layer, *t, &ctx, settings, ctl)
        };
        if let Some((src, mut data)) = prepared {
            if !hold_back(&mut data, &src) {
                return (*t, TileData::Samples(Vec::new()));
            }
            if let Some(sel) = selection {
                restore_alpha(alpha_kept, &mut data, *t, &src);
                mix_selection(&mut data, *t, sel, &src, fmt.alpha);
            }
            tick();
            return (*t, finish(data));
        }
        let owned;
        let src = match (&shared, halo) {
            (Some(s), _) => s,
            (None, Halo::Radius(r)) => {
                owned = match extent {
                    // Only the pixels inside the image count (#29871).
                    Some(e) if matches!(params, FilterParams::FieldBlur { .. }) => Image::read(surface, t.inflate(r).intersect(&e)),
                    Some(e) => Image::read_clamped(surface, t.inflate(r), e),
                    None => Image::read(surface, t.inflate(r)),
                };
                &owned
            }
            // `shared` is always read for global filters; read the same image if it weren't.
            (None, Halo::Bounds) => {
                owned = global_source(surface, params, area, bounds);
                &owned
            }
        };
        let Some(mut data) = (match (&shape, &radial) {
            _ if gallery.is_some() => gallery.as_ref().map(|g| g.run(src, *t, &ctx)),
            (Some(shape), _) => shape.checked_run(src, *t, &ctx, ctl),
            (None, Some(plan)) => match plan.filter(src, *t, &ctx, ctl) {
                Some(data) => Some(data),
                None if ctl.cancelled() => None,
                None => Some(kernel(params, src, *t, &ctx)),
            },
            (None, None) => match *params {
                FilterParams::Blur { transparency_locked } if fmt.sample == photocraft_color::SampleType::U8 => {
                    Some(other2::blur_kernel_u8(src, *t, &ctx, transparency_locked))
                }
                FilterParams::BlurMore { transparency_locked } => Some(other2::blur_more_kernel_u8(src, *t, &ctx, transparency_locked)),
                FilterParams::HighPass { radius } if ab_mid.is_some() => Some(sharpen::high_pass_with(src, *t, &ctx, radius, ab_mid)),
                FilterParams::AddNoise { amount, distribution, monochromatic, seed } => {
                    Some(noise::add(src, *t, &ctx, amount, distribution, monochromatic, seed, dither_noise))
                }
                FilterParams::UnsharpMask { amount, radius, threshold } => sharpen::exact::run(src, *t, &ctx, amount, radius, threshold, ctl),
                FilterParams::UnsharpMaskGaussian { amount, radius, threshold } => {
                    sharpen::exact::run_gaussian(src, *t, &ctx, (amount, radius, threshold), ctl)
                }
                // Only 8-bit Custom in an RGB document rounds in whole numbers, and a kernel is told
                // neither the depth nor the document's mode (Indexed and Multichannel layers are RGB too).
                FilterParams::Custom { kernel: ref weights, scale, offset } if rgb_document && fmt.sample == photocraft_color::SampleType::U8 => {
                    Some(other2::custom_8bit(src, *t, &ctx, weights, scale, offset))
                }
                FilterParams::SmartSharpen { amount, radius, .. } => {
                    let fast = preview_scale.and_then(|scale| sharpen::preview::run(src, *t, fmt.alpha, radius, scale, ctl, sharpen::smart_combine(amount)));
                    fast.or_else(|| sharpen::smart_with(src, *t, &ctx, amount, radius, ctl))
                }
                FilterParams::ReduceNoise { .. } => {
                    let measured = fmt.mode == photocraft_color::ColorMode::Rgb && fmt.sample == photocraft_color::SampleType::U8 && rgb_document;
                    Some(reduce_noise_in(params, src, *t, &ctx, measured))
                }
                // A kernel is told neither the depth nor the document's mode (Indexed and Multichannel
                // layers are RGB too), so the tile code picks Lens Blur's noise scaling.
                FilterParams::LensBlur { .. } => Some(lens_blur_kernel(
                    params,
                    src,
                    *t,
                    &ctx,
                    !rgb_document || fmt.mode != photocraft_color::ColorMode::Rgb || fmt.sample != photocraft_color::SampleType::U8,
                )),
                FilterParams::DeInterlace { eliminate_even, interpolate: true } => Some(video::interpolate_field(src, *t, &ctx, eliminate_even, fmt.sample)),
                FilterParams::HsbHsl { input, output } if rgb_document => Some(other2::hsb_hsl(src, *t, &ctx, input, output, fmt.sample)),
                FilterParams::Emboss { angle, height, amount } => Some(stylize::emboss(src, *t, &ctx, angle, height, amount, fmt.sample)),
                FilterParams::TraceContour { level, upper } => Some(stylize2::trace_contour(src, *t, &ctx, level, upper, fmt.sample)),
                FilterParams::Extrude { kind, size, depth, level_based, solid_front, mask_incomplete, seed } => Some(stylize2::extrude(
                    src,
                    *t,
                    &ctx,
                    &stylize2::ExtrudeSpec::new(kind, size, depth, level_based, solid_front, mask_incomplete, extrude_edge, seed),
                )),
                FilterParams::ColorHalftone { max_radius, angles } => {
                    Some(pixelate::color_halftone(src, *t, &ctx, halftone_extent.unwrap_or(src.rect), max_radius, angles))
                }
                FilterParams::Minimum { radius, preserve } => Some(min_max_ink(src, *t, &ctx, radius, false, preserve, Some(fmt.sample))),
                _ => Some(kernel(params, src, *t, &ctx)),
            },
        }) else {
            return (*t, TileData::Samples(Vec::new()));
        };
        if !hold_back(&mut data, src) {
            return (*t, TileData::Samples(Vec::new()));
        }
        if let Some(sel) = selection {
            if matches!(params, FilterParams::DustAndScratches { .. }) {
                restore_unselected(&mut data, *t, sel, src);
            } else {
                if matches!(params, FilterParams::ReduceNoise { .. }) {
                    denoise::fade_colour_change(&mut data, *t, sel, src, &ctx);
                }
                restore_alpha(alpha_kept, &mut data, *t, src);
                mix_selection(&mut data, *t, sel, src, fmt.alpha);
            }
        }
        tick();
        (*t, finish(data))
    };
    // Tiles are filtered in groups of about RESULT_BUDGET bytes (at least one per core) and each
    // group is written before the next starts, so a huge layer never holds all its results as
    // floats at once.
    #[cfg(not(target_arch = "wasm32"))]
    let threads = rayon::current_num_threads();
    #[cfg(target_arch = "wasm32")]
    let threads = 1;
    let per_tile = (tile.max(1) as usize).pow(2) * fmt.channels() * std::mem::size_of::<f32>();
    let group = (RESULT_BUDGET / per_tile.max(1)).max(threads).max(1);
    for chunk in tiles.chunks(group) {
        if ctl.cancelled() {
            return None;
        }
        #[cfg(not(target_arch = "wasm32"))]
        let results: Vec<(Rect, TileData)> = {
            use rayon::prelude::*;
            chunk.par_iter().map(run).collect()
        };
        #[cfg(target_arch = "wasm32")]
        let results: Vec<(Rect, TileData)> = chunk.iter().map(run).collect();
        if ctl.cancelled() {
            return None;
        }
        // Checked filters can reject malformed geometry or an allocation failure.
        // Do not hand an incomplete tile to Surface::write_region.
        if (shape.is_some() || checked_sharpen)
            && results.iter().any(|(t, data)| {
                let pixels = t.width() as usize * t.height() as usize;
                match data {
                    TileData::Samples(v) => v.len() != pixels * fmt.channels(),
                    TileData::Encoded(v) => v.len() != pixels * fmt.bytes_per_pixel(),
                }
            })
        {
            return None;
        }
        for (t, data) in results {
            match data {
                TileData::Samples(data) => {
                    out.write_region(t, &data);
                    photocraft_raster::scratch::give(data);
                }
                TileData::Encoded(data) => out.write_interleaved(t, &data),
            }
        }
    }
    out.prune();
    ctl.progress(1.0);
    Some(out)
}

fn output_tiles(area: Rect, step_x: i32, step_y: i32) -> Vec<Rect> {
    let mut tiles = Vec::new();
    let mut y = area.y0;
    while y < area.y1 {
        let mut x = area.x0;
        while x < area.x1 {
            tiles.push(Rect::new(x, y, x.saturating_add(step_x).min(area.x1), y.saturating_add(step_y).min(area.y1)));
            x = x.saturating_add(step_x);
        }
        y = y.saturating_add(step_y);
    }
    tiles
}

/// [`apply_tiled_with`] for the blurs run as box passes ([`blur::box_widths`]): the whole area at
/// once (in column bands of about [`RESULT_BUDGET`] bytes of floats), so the wide halo of a large
/// radius is read once rather than around every tile. Pixels beyond `extent` repeat its edge, as
/// [`Image::read_clamped`] does for tiles; without one the surface is read (transparent where empty).
fn apply_box_blur(
    surface: &Surface,
    params: &FilterParams,
    area: Rect,
    extent: Option<Rect>,
    selection: Option<&Surface>,
    boxes: &[usize],
    ctl: &photocraft_raster::Interrupt,
) -> Option<Surface> {
    let mut out = surface.clone();
    let fmt = surface.format();
    let n = fmt.channels();
    let ab_mid = sharpen::lab_ab_mid(fmt.mode, fmt.sample);
    let reach = i32::try_from(boxes.iter().map(|w| w / 2).sum::<usize>()).unwrap_or(i32::MAX);
    let grown = area.inflate(reach);
    let src = extent.map(|e| grown.intersect(&e)).filter(|r| !r.is_empty()).unwrap_or(grown);
    let read = |r: Rect, buf: &mut Vec<f32>| surface.read_region_into(r, buf);
    // Per output column: the horizontal results for every source row, plus the final samples.
    let column_bytes = (src.height() as usize + area.height() as usize) * n * std::mem::size_of::<f32>();
    let band = i32::try_from(RESULT_BUDGET / column_bytes.max(1)).unwrap_or(i32::MAX).max(blur::STRIP) / blur::STRIP * blur::STRIP;
    let bands: Vec<Rect> = (area.x0..area.x1).step_by(band as usize).map(|x| Rect::new(x, area.y0, x.saturating_add(band).min(area.x1), area.y1)).collect();
    for (i, b) in bands.iter().enumerate() {
        let strips = blur::box_blur(src, &read, *b, (n, fmt.alpha), boxes, matches!(params, FilterParams::GaussianBlur { .. }), ctl)?;
        // Each strip lies in one tile column: the columns' tiles are written in parallel.
        let mut columns: Vec<(Surface, Vec<blur::Strip>)> = Vec::new();
        for (t, data) in strips {
            match columns.last_mut() {
                Some((_, v)) if v.first().is_some_and(|(r, _)| r.x0.div_euclid(photocraft_geom::TILE_SIZE) == t.x0.div_euclid(photocraft_geom::TILE_SIZE)) => {
                    v.push((t, data))
                }
                _ => columns.push((Surface::with_default(fmt, &surface.default_pixel()), vec![(t, data)])),
            }
        }
        for (s, v) in &mut columns {
            let r = v.iter().fold(Rect::EMPTY, |acc, (t, _)| if acc.is_empty() { *t } else { acc.union(t) });
            s.put_tiles(out.take_tiles(r));
        }
        let write = |(s, v): &mut (Surface, Vec<blur::Strip>)| {
            for (t, data) in v.iter_mut() {
                let high_pass = matches!(params, FilterParams::HighPass { .. });
                if high_pass || selection.is_some() {
                    let original = Image::read(surface, *t);
                    if high_pass {
                        sharpen::high_pass_residual(data, &original.data, n, fmt.alpha, ab_mid);
                    }
                    if let Some(sel) = selection {
                        mix_selection(data, *t, sel, &original, fmt.alpha);
                    }
                }
                s.write_region(*t, data);
                photocraft_raster::scratch::give(std::mem::take(data));
            }
        };
        #[cfg(not(target_arch = "wasm32"))]
        {
            use rayon::prelude::*;
            columns.par_iter_mut().for_each(write);
        }
        #[cfg(target_arch = "wasm32")]
        columns.iter_mut().for_each(write);
        for (s, _) in columns {
            out.put_tiles(s.tiles().map(|(c, t)| (*c, t.clone())));
        }
        ctl.progress(0.98 * (i + 1) as f32 / bands.len() as f32);
    }
    out.prune();
    if ctl.cancelled() {
        return None;
    }
    ctl.progress(1.0);
    Some(out)
}

/// Whether the caller puts the opacity back after `params` ([`with_alpha_kept`]) on a surface that has one. Read on the calling thread.
fn alpha_kept_for(params: &FilterParams, alpha: bool) -> bool {
    alpha && matches!(params, FilterParams::SmartSharpen { .. }) && sharpen::alpha_kept()
}

/// When `kept`, puts the opacity of `orig` back in filtered `data` for `t`, so that a selection mixes the colours by its
/// coverage alone.
fn restore_alpha(kept: bool, data: &mut [f32], t: Rect, orig: &Image) {
    if !kept {
        return;
    }
    let w = t.width() as usize;
    let n = orig.ch.max(1);
    for (i, px) in data.chunks_exact_mut(n).enumerate() {
        if let Some(last) = px.last_mut() {
            *last = orig.get(t.x0 + (i % w) as i32, t.y0 + (i / w) as i32, n - 1);
        }
    }
}

/// Mixes filtered `data` for `t` back toward the original pixels in `orig` by the selection's
/// coverage (channel 0 of `sel`). Changing alpha requires premultiplied colour interpolation;
/// otherwise hidden colours leak into feathered edges and alpha-removing filters darken them.
fn mix_selection(data: &mut [f32], t: Rect, sel: &Surface, orig: &Image, alpha: bool) {
    let w = t.width() as usize;
    // The selection over `t` read once, not a lookup and an allocation per pixel (#4533).
    let mask = sel.read_region(t);
    let sc = sel.channels().max(1);
    for (i, px) in data.chunks_exact_mut(orig.ch.max(1)).enumerate() {
        let (x, y) = (t.x0 + (i % w) as i32, t.y0 + (i / w) as i32);
        let k = mask.get(i * sc).copied().unwrap_or(0.0).clamp(0.0, 1.0);
        if k >= 1.0 {
            continue;
        }
        if k <= 0.0 {
            for (c, v) in px.iter_mut().enumerate() {
                *v = orig.get(x, y, c);
            }
            continue;
        }
        if alpha {
            let a = px.len() - 1;
            let original_alpha = orig.get(x, y, a);
            let filtered_alpha = px[a];
            if original_alpha != filtered_alpha {
                let mut mixed_alpha = original_alpha + (filtered_alpha - original_alpha) * k;
                if !mixed_alpha.is_finite() && original_alpha.is_finite() && filtered_alpha.is_finite() && k.is_finite() {
                    let precise = f64::from(original_alpha) + (f64::from(filtered_alpha) - f64::from(original_alpha)) * f64::from(k);
                    if precise.is_finite() && precise.abs() <= f64::from(f32::MAX) {
                        mixed_alpha = precise as f32;
                    }
                }
                let original_weight = original_alpha * (1.0 - k);
                let filtered_weight = filtered_alpha * k;
                // A colour with no weight is left out, not multiplied by zero: a hidden NaN or
                // infinite colour (a 32-bit layer's) must not come back into the result.
                let part = |colour: f32, weight: f32| if weight == 0.0 { 0.0 } else { colour * weight };
                for (c, v) in px[..a].iter_mut().enumerate() {
                    let original = orig.get(x, y, c);
                    let filtered = *v;
                    *v = if mixed_alpha > 0.0 { (part(original, original_weight) + part(filtered, filtered_weight)) / mixed_alpha } else { 0.0 };
                    if !v.is_finite() && [original, filtered, original_alpha, filtered_alpha, k].into_iter().all(f32::is_finite) {
                        let ow = f64::from(original_alpha) * (1. - f64::from(k));
                        let fw = f64::from(filtered_alpha) * f64::from(k);
                        let alpha = ow + fw;
                        let precise = if alpha > 0. { f64::from(original) + (f64::from(filtered) - f64::from(original)) * (fw / alpha) } else { 0. };
                        if precise.is_finite() && precise.abs() <= f64::from(f32::MAX) {
                            *v = precise as f32;
                        }
                    }
                }
                px[a] = mixed_alpha;
                continue;
            }
        }
        for (c, v) in px.iter_mut().enumerate() {
            let o = orig.get(x, y, c);
            let filtered = *v;
            *v = o + (filtered - o) * k;
            if !v.is_finite() && [o, filtered, k].into_iter().all(f32::is_finite) {
                let precise = f64::from(o) + (f64::from(filtered) - f64::from(o)) * f64::from(k);
                if precise.is_finite() && precise.abs() <= f64::from(f32::MAX) {
                    *v = precise as f32;
                }
            }
        }
    }
}

/// The selection step of Dust & Scratches: any coverage takes the filtered pixel whole, because a
/// partial mix would leave faded dust along a feathered edge. Pixels with none keep the original.
fn restore_unselected(data: &mut [f32], t: Rect, sel: &Surface, orig: &Image) {
    let w = t.width() as usize;
    let mask = sel.read_region(t);
    let sc = sel.channels().max(1);
    for (i, px) in data.chunks_exact_mut(orig.ch.max(1)).enumerate() {
        if mask.get(i * sc).is_some_and(|k| *k > 0.0) {
            continue;
        }
        let (x, y) = (t.x0 + (i % w) as i32, t.y0 + (i / w) as i32);
        for (c, v) in px.iter_mut().enumerate() {
            *v = orig.get(x, y, c);
        }
    }
}

/// Bytes of float filter results held at once by [`apply_tiled`].
const RESULT_BUDGET: usize = 256 << 20;

#[cfg(test)]
mod artistic_plastic_wrap_tests;

#[cfg(test)]
mod wave_sine_shape_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod filter_gallery_sumi_e_ink_tests;

#[cfg(test)]
mod zigzag_mapping_tests;

#[cfg(test)]
mod wave_generator_sum_tests;

#[cfg(test)]
mod wave_wrap_seam_tests;

#[cfg(test)]
mod filter_gallery_craquelure_tests;

#[cfg(test)]
mod wave_triangle_square_tests;

#[cfg(test)]
mod artistic_rough_pastels_tests;

#[cfg(test)]
mod wind_blast_tests;

#[cfg(test)]
mod wind_step_edge_tests;

#[cfg(test)]
mod wind_stagger_tests;

#[cfg(test)]
mod filter_gallery_crosshatch_lines_tests;

#[cfg(test)]
mod fragment_result_tests;

#[cfg(test)]
mod fibers_variance_strength_tests;

/// The direct Radial Blur sampler through the identical source/selection/tile pipeline.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn apply_radial_reference(
    surface: &Surface,
    params: &FilterParams,
    area: Rect,
    bounds: Rect,
    selection: Option<&Surface>,
    extent: Rect,
    ctl: &photocraft_raster::Interrupt,
) -> Option<Surface> {
    apply_tiled_with_impl(surface, params, area.intersect(&extent), bounds, selection, auto_tile(params, bounds), Some(extent), ctl, ApplyQuality::Reference)
}

#[cfg(test)]
mod selected_alpha_tests {
    use super::*;
    use photocraft_color::{ColorMode, PixelFormat, SampleType};

    #[test]
    /// Compare declared alpha capability to actual channel-selective noise/convolution pixels across native models and
    /// depths.
    fn selective_filters_declare_transparency_only_for_selected_alpha() {
        let bounds = Rect::new(0, 0, 4, 3);
        for mode in [ColorMode::Grayscale, ColorMode::Rgb, ColorMode::Cmyk] {
            for depth in SampleType::ALL {
                let format = PixelFormat::new(mode, depth, true);
                let mut source = Surface::new(format);
                let mut pixel = vec![0.4; format.channels()];
                *pixel.last_mut().unwrap() = 0.6;
                source.fill_rect(bounds, &pixel);
                for alpha in [false, true] {
                    let mut amounts = vec![30.; format.channels()];
                    *amounts.last_mut().unwrap() = if alpha { 100. } else { 0. };
                    let noise = FilterParams::ChannelNoise(channel_noise::Params {
                        amounts,
                        distribution: Distribution::Uniform,
                        monochromatic: false,
                        relative: false,
                        seed: 71,
                    });
                    let mut channels = vec![true; format.channels()];
                    *channels.last_mut().unwrap() = alpha;
                    let mut kernel = vec![0.; 25];
                    kernel[12] = 0.5;
                    let convolution = FilterParams::Convolution(convolution::Params {
                        kernel,
                        scale: 1.,
                        offset: 0.,
                        channels,
                        alpha_weighted: false,
                        edge: convolution::Edge::Repeat,
                    });
                    for filter in [noise, convolution] {
                        assert_eq!(filter.makes_transparency(), alpha, "{mode:?} {depth:?}");
                        let out = apply_in_with(&source, &filter, bounds, bounds, None, bounds, &photocraft_raster::Interrupt::NONE).unwrap();
                        if alpha {
                            assert_ne!(out.pixel(1, 1).last(), source.pixel(1, 1).last());
                        } else {
                            for y in 0..3 {
                                for x in 0..4 {
                                    assert_eq!(out.pixel(x, y).last(), source.pixel(x, y).last());
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod artistic_underpainting_tests;

#[cfg(test)]
mod artistic_film_grain_tests;
#[cfg(test)]
mod artistic_highlights_tests;
#[cfg(test)]
mod artistic_smudge_stick_tests;
#[cfg(test)]
mod custom_rounding_tests;
#[cfg(test)]
mod custom_transparent_edge_tests;
#[cfg(test)]
mod custom_zero_matrix_tests;
#[cfg(test)]
mod deinterlace_duplication_tests;
#[cfg(test)]
mod deinterlace_interpolation_tests;
#[cfg(test)]
mod dust_and_scratches_alpha_tests;
#[cfg(test)]
mod dust_and_scratches_feather_tests;
#[cfg(test)]
mod dust_and_scratches_threshold_tests;
#[cfg(test)]
mod dust_and_scratches_whole_pixel_tests;
#[cfg(test)]
mod extrude_grid_tests;
#[cfg(test)]
mod extrude_level_height_tests;
#[cfg(test)]
mod extrude_projection_tests;
#[cfg(test)]
mod extrude_pyramid_tests;
#[cfg(test)]
mod extrude_side_shade_tests;
#[cfg(test)]
mod extrude_transparency_tests;
#[cfg(test)]
mod filter_gallery_accented_edges_rims_tests;
#[cfg(test)]
mod filter_gallery_glowing_edges_transparency_tests;
#[cfg(test)]
mod filter_gallery_grain_contrast_tests;
#[cfg(test)]
mod filter_gallery_grain_sprinkles_tests;
#[cfg(test)]
mod filter_gallery_grain_stippled_tests;
#[cfg(test)]
mod filter_gallery_grain_streaks_tests;
#[cfg(test)]
mod filter_gallery_grain_strength_tests;
#[cfg(test)]
mod filter_gallery_graphic_pen_tests;
#[cfg(test)]
mod filter_gallery_patchwork_relief_tests;
#[cfg(test)]
mod filter_gallery_patchwork_squares_tests;
#[cfg(test)]
mod filter_gallery_photocopy_tests;
#[cfg(test)]
mod filter_gallery_spatter_colors_tests;
#[cfg(test)]
mod filter_gallery_stained_glass_light_tests;

#[cfg(test)]
mod filter_gallery_texturizer_textures_tests;

#[cfg(test)]
mod filter_gallery_texturizer_relief_tests;
#[cfg(test)]
mod high_pass_lab16_neutral_tests;
#[cfg(test)]
mod high_pass_small_radius_tests;
#[cfg(test)]
mod hsb_hsl_decode_tests;
#[cfg(test)]
mod lens_flare_prime35_tests;
#[cfg(test)]
mod mezzotint_lab_tests;
#[cfg(test)]
mod mezzotint_strokes_tests;
#[cfg(test)]
mod minimum_32_bit_tests;
#[cfg(test)]
mod minimum_maximum_transparency_tests;
#[cfg(test)]
mod oil_edges_tests;
#[cfg(test)]
mod oil_relief_tests;
#[cfg(test)]
mod oil_scale_tests;
#[cfg(test)]
mod paint_bucket_alpha_edge_tests;
#[cfg(test)]
mod paint_bucket_transparent_seed_tests;
#[cfg(test)]
mod pinch_profile_tests;
#[cfg(test)]
mod polar_non_square_tests;
#[cfg(test)]
mod radial_blur_good_grain_tests;
#[cfg(test)]
mod radial_blur_zoom_extent_tests;
#[cfg(test)]
mod reduce_noise_color_tests;
#[cfg(test)]
mod reduce_noise_feather_tests;
#[cfg(test)]
mod reduce_noise_jpeg_tests;
#[cfg(test)]
mod reduce_noise_sharpen_tests;
#[cfg(test)]
mod reduce_noise_strength_tests;
#[cfg(test)]
mod ripple_pattern_tests;
#[cfg(test)]
mod shear_curve_interpolation_tests;
#[cfg(test)]
mod shear_height_scale_tests;
#[cfg(test)]
mod smart_sharpen_alpha_tests;
#[cfg(test)]
mod smart_sharpen_reduce_noise_tests;
#[cfg(test)]
mod spherize_edge_tests;
#[cfg(test)]
mod tiles_grid_tests;

#[cfg(test)]
mod artistic_watercolor_tests;

#[cfg(test)]
mod clouds_cmyk_tests;
#[cfg(test)]
mod twirl_mapping_tests;
#[cfg(test)]
mod wind_streak_length_tests;

#[cfg(test)]
mod find_edges_transparency_tests;

#[cfg(test)]
mod shape_blur_built_in_edges_tests;
#[cfg(test)]
mod unsharp_mask_small_radius_tests;
