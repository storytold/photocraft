//! The levels an 8-bit Lab pixel takes from a painted colour (#28550), as measured in the reference application.
//!
//! A colour goes through a 15-bit value first. The level that is *stored* is that value cut to 8 bits in its upper
//! half and rounded below; the level Pencil Auto Erase *compares* with is the nearest one. The two can differ by one.

/// The 15-bit values (0..=32768) of normalised Lab samples (L / 100, (a + 128) / 255, (b + 128) / 255).
fn fifteen_bit(lab: [f32; 3]) -> [u32; 3] {
    let v = |sample: f32, scale: f32| (sample.clamp(0.0, 1.0) * scale + 0.5) as u32;
    // L x 327.68, and (a + 128) x 128.
    [v(lab[0], 32768.0), v(lab[1], 255.0 * 128.0), v(lab[2], 255.0 * 128.0)]
}

/// `v` of 32768 as the nearest of 255 levels.
fn nearest(v: u32) -> u8 {
    ((v * 255 + 16384) / 32768).min(255) as u8
}

/// The bytes a fully covered pixel stores for normalised Lab samples.
pub fn stored_levels(lab: [f32; 3]) -> [u8; 3] {
    fifteen_bit(lab).map(|v| if v >= 16384 { (v / 128).min(255) as u8 } else { nearest(v) })
}

/// [`stored_levels`] as normalised samples, which an 8-bit surface stores as exactly those bytes.
pub fn stored_samples(lab: [f32; 3]) -> [f32; 3] {
    stored_levels(lab).map(|level| f32::from(level) / 255.0)
}

/// The bytes a pixel must have to count as the colour for Pencil Auto Erase.
pub fn compared_levels(lab: [f32; 3]) -> [u8; 3] {
    let [l, a, b] = fifteen_bit(lab);
    let ab = |v: u32| ((v + 64) / 128).min(255) as u8;
    [nearest(l), ab(a), ab(b)]
}
