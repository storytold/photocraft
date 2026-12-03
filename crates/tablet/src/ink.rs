//! Windows Ink pen tilt packing for the atomic `windows.rs`'s hooks share with the UI thread.
//! Pure (no Windows calls), so it is tested on every platform.

/// `PEN_MASK_TILT_X` (winuser.h): `POINTER_PEN_INFO::tiltX` is valid.
pub const PEN_MASK_TILT_X: u32 = 0x00000004;

/// `PEN_MASK_TILT_Y` (winuser.h): `POINTER_PEN_INFO::tiltY` is valid.
pub const PEN_MASK_TILT_Y: u32 = 0x00000008;

/// No pen in range. Each axis half is `i16::MIN`, which [`encode_tilt`] never produces (it clamps
/// to -90..90), so no real reading decodes as `None`.
pub const NO_TILT: u32 = 0x8000_8000;

/// Pure encoding of the pen's tilt in degrees (`tiltX`, `tiltY`: -90..90, +x to the right, +y
/// towards the user) for the atomic the hooks share with the UI thread. A tilt the pen does not
/// report (`pen_mask` without `PEN_MASK_TILT_X`/`_Y`) is 0 on that axis.
pub fn encode_tilt(pen_mask: u32, tilt_x: i32, tilt_y: i32) -> u32 {
    let axis = |valid: bool, v: i32| if valid { v.clamp(-90, 90) as i16 as u16 as u32 } else { 0 };
    axis(pen_mask & PEN_MASK_TILT_X != 0, tilt_x) | (axis(pen_mask & PEN_MASK_TILT_Y != 0, tilt_y) << 16)
}

/// The tilt [`encode_tilt`] stored, or `None` for [`NO_TILT`].
pub fn decode_tilt(v: u32) -> Option<(i32, i32)> {
    (v != NO_TILT).then_some(((v & 0xFFFF) as u16 as i16 as i32, (v >> 16) as u16 as i16 as i32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tilt_is_packed_clamped_and_masked() {
        let both = PEN_MASK_TILT_X | PEN_MASK_TILT_Y;
        assert_eq!(decode_tilt(encode_tilt(both, -35, 60)), Some((-35, 60)));
        assert_eq!(decode_tilt(encode_tilt(both, -200, 200)), Some((-90, 90)), "clamped to the documented range");
        assert_eq!(decode_tilt(encode_tilt(PEN_MASK_TILT_X, 20, 45)), Some((20, 0)), "an axis the pen does not report is upright");
        assert_eq!(decode_tilt(encode_tilt(0, 20, 45)), Some((0, 0)));
        assert_eq!(decode_tilt(NO_TILT), None, "no pen in range");
    }

    #[test]
    fn no_tilt_is_not_a_reading() {
        let both = PEN_MASK_TILT_X | PEN_MASK_TILT_Y;
        // (-1, -1) packs to 0xFFFF_FFFF, which the old u32::MAX sentinel swallowed.
        assert_eq!(decode_tilt(encode_tilt(both, -1, -1)), Some((-1, -1)));
        for x in -90..=90 {
            for y in -90..=90 {
                assert_ne!(encode_tilt(both, x, y), NO_TILT, "({x}, {y})");
            }
        }
        // Initialisation and pen leave store NO_TILT, which still reads as no tilt.
        assert_eq!(decode_tilt(NO_TILT), None);
    }
}
