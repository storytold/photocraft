//! Hue/Saturation preset files (`.ahu`, photocraft #14756): what the Hue/Saturation dialog's
//! Save Preset… writes and Load Preset… reads.
//!
//! The file is the Hue/Saturation block of the public PSD file format specification on its own,
//! 100 bytes of big-endian 16-bit values: version 2, the Colorize flag and a padding byte, the
//! Colorize hue / saturation / lightness, the master hue / saturation / lightness, then for each of
//! the six ranges its four range values followed by its hue / saturation / lightness. The PSD
//! reader and writer (`adjust_map`, block `hue2`) hold that layout; this module frames it as a
//! file and refuses bytes that are not one. Both sets are written whichever is active, so the
//! Colorize slots hold the Colorize values even with Colorize off.

use photocraft_doc::Adjustment;
use photocraft_doc::adjust::{HUE_SATURATION_COLORIZE_DEFAULTS, HUE_SATURATION_MASTER_DEFAULTS};

/// The extension of a Hue/Saturation preset file.
pub const EXT: &str = "ahu";
/// A preset file's length in bytes.
pub const LEN: usize = 100;
/// The layout version this reads and writes.
const VERSION: u16 = 2;

/// The preset file of a Hue/Saturation adjustment; `None` for another kind.
pub fn write(adj: &Adjustment) -> Option<Vec<u8>> {
    crate::adjust_map::hue_saturation_bytes(adj)
}

/// The Hue/Saturation adjustment a preset file holds. A file of another length or version, a
/// Colorize flag other than 0 or 1, or a value outside what the dialog can hold is an error.
pub fn read(bytes: &[u8]) -> Result<Adjustment, String> {
    if bytes.len() != LEN {
        return Err(format!("not a Hue/Saturation preset file: {} bytes, not {LEN}", bytes.len()));
    }
    let [v0, v1, flag, ..] = *bytes else { return Err("not a Hue/Saturation preset file".into()) };
    let version = u16::from_be_bytes([v0, v1]);
    if version != VERSION {
        return Err(format!("unsupported Hue/Saturation preset version {version}"));
    }
    if flag > 1 {
        return Err(format!("not a Hue/Saturation preset file: Colorize flag {flag}"));
    }
    let adj = crate::adjust_map::hue_saturation(bytes).ok_or("not a Hue/Saturation preset file")?;
    let Adjustment::HueSaturation { hue, saturation, lightness, colorize, ranges, inactive } = &adj else {
        return Err("not a Hue/Saturation preset file".into());
    };
    let active = [*hue, *saturation, *lightness];
    let (master, colorized) =
        if *colorize { (inactive.unwrap_or(HUE_SATURATION_MASTER_DEFAULTS), active) } else { (active, inactive.unwrap_or(HUE_SATURATION_COLORIZE_DEFAULTS)) };
    // The Colorize hue is read as 0..360 whatever is stored; every other value has the range the
    // dialog's slider has.
    let shift = |[h, s, l]: [f32; 3]| (-180.0..=180.0).contains(&h) && (-100.0..=100.0).contains(&s) && (-100.0..=100.0).contains(&l);
    let tint = |[_, s, l]: [f32; 3]| (0.0..=100.0).contains(&s) && (-100.0..=100.0).contains(&l);
    if !shift(master) {
        return Err("Hue/Saturation preset file: the master values are out of range".into());
    }
    if !tint(colorized) {
        return Err("Hue/Saturation preset file: the Colorize values are out of range".into());
    }
    if !ranges.iter().all(|r| shift([r.hue, r.saturation, r.lightness])) {
        return Err("Hue/Saturation preset file: a colour range's values are out of range".into());
    }
    Ok(adj)
}

#[cfg(test)]
#[path = "ahu_preset_tests.rs"]
mod tests;
