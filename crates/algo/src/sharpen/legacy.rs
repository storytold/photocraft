//! Smart Sharpen's older variant, Use Legacy with More Accurate (#32024).
//!
//! For Lens Blur it is an unsharp mask whose blur `H` is a filled disc centred on the pixel, half a pixel wider than
//! the dialog's Radius: `y + A (y - Hy)` with `A` = Amount / 100. More Accurate takes a second step of the blur away,
//! `+ 0.9 A² (y - 2Hy + HHy)`, the next term of the same Van Cittert series the newer variant uses
//! ([`super::remove`]). Both meet the edges measured for #32024 (100 %, 3 px) within a level; other radii follow the
//! same rule and were not measured.
//!
//! For Gaussian Blur the older variant is the Gaussian filter [`super::smart`] without Reduce Noise, which the
//! measured row confirms. Motion Blur under Use Legacy and More Accurate for the other two blurs were not measured:
//! Motion Blur keeps the newer variant's pixels, and More Accurate changes Lens Blur alone. The older variant has no
//! Reduce Noise.

use crate::{SharpenBlur, SharpenOptions};

/// The weight of the second step at Amount 100 %; it grows with the square of Amount.
const SECOND: f64 = 0.9;

/// Whether `blur` has a point spread and weights of its own in the older variant.
pub(crate) fn has_own_recipe(blur: SharpenBlur, options: &SharpenOptions) -> bool {
    options.legacy && blur == SharpenBlur::Lens
}

/// The disc's radius for the dialog's `radius`.
pub(crate) fn disc_radius(radius: f64) -> f64 {
    radius + 0.5
}

/// The weights of the first and the second step for `amount` as a share (1 is 100 %).
pub(crate) fn weights(amount: f64, more_accurate: bool) -> (f64, f64) {
    (amount, if more_accurate { SECOND * amount * amount } else { 0.0 })
}

/// Reduce Noise as the filter uses it: the older variant has none.
pub(crate) fn reduce_noise(reduce_noise: f32, options: &SharpenOptions) -> f32 {
    if options.legacy { 0.0 } else { reduce_noise }
}
