//! The packed sRGB BGRA subset of Windows CF_DIBV5. The four masks are fields of the V5 header.
//! With no palette or profile, the pixels follow that header directly.
//! <https://learn.microsoft.com/en-us/windows/win32/api/wingdi/ns-wingdi-bitmapv5header>

pub(super) const HEADER_BYTES: usize = 124;
const BITFIELDS: u32 = 3;
const SRGB: u32 = 0x7352_4742;
const BGRA_MASKS: [u32; 4] = [0x00FF_0000, 0x0000_FF00, 0x0000_00FF, 0xFF00_0000];
const EXTRA_MASK_BYTES: usize = 3 * size_of::<u32>();

pub(super) struct PackedBgra {
    width: u32,
    height: u32,
    bottom_up: bool,
    row_bytes: usize,
    pixel_bytes: usize,
}

impl PackedBgra {
    /// Recognize the exact packed layout before copying the clipboard payload.
    pub(super) fn from_header(header: &[u8; HEADER_BYTES], allocation_bytes: usize) -> Option<Self> {
        let word = |at| header.get(at..at + 4)?.try_into().ok().map(u32::from_le_bytes);
        if word(0)? != HEADER_BYTES as u32
            || header[12..16] != [1, 0, 32, 0]
            || word(16)? != BITFIELDS
            || word(32)? != 0
            || [word(40)?, word(44)?, word(48)?, word(52)?] != BGRA_MASKS
            || word(56)? != SRGB
            || word(112)? != 0
            || word(116)? != 0
        {
            return None;
        }

        let width = u32::try_from(word(4)? as i32).ok()?;
        let signed_height = word(8)? as i32;
        let height = signed_height.unsigned_abs();
        let row_bytes = usize::try_from(width).ok()?.checked_mul(4)?;
        let pixel_bytes = row_bytes.checked_mul(usize::try_from(height).ok()?)?;
        let reported_bytes = usize::try_from(word(20)?).ok()?;
        let allocation_tail = allocation_bytes.checked_sub(HEADER_BYTES.checked_add(pixel_bytes)?)?;
        // GlobalSize can include slack. Leave allocations large enough for the alternate three-mask prefix to the normal decoder.
        if pixel_bytes == 0 || reported_bytes != 0 && reported_bytes != pixel_bytes || allocation_tail >= EXTRA_MASK_BYTES {
            return None;
        }
        Some(Self { width, height, bottom_up: signed_height > 0, row_bytes, pixel_bytes })
    }

    /// The header and pixels the reader copies, excluding the allocation tail.
    pub(super) fn byte_len(&self) -> usize {
        HEADER_BYTES + self.pixel_bytes
    }

    /// Return top-down RGBA while retaining the original alpha bytes and reusing the data buffer.
    pub(super) fn decode(self, mut dib: Vec<u8>) -> Option<(u32, u32, Vec<u8>)> {
        if dib.len() != self.byte_len() {
            return None;
        }
        dib.copy_within(HEADER_BYTES.., 0);
        dib.truncate(self.pixel_bytes);
        if self.bottom_up {
            let rows = self.pixel_bytes / self.row_bytes;
            for row in 0..rows / 2 {
                let (first, last) = dib.split_at_mut((rows - 1 - row) * self.row_bytes);
                first[row * self.row_bytes..(row + 1) * self.row_bytes].swap_with_slice(&mut last[..self.row_bytes]);
            }
        }
        for pixel in dib.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        Some((self.width, self.height, dib))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Synthetic, distinct rows and RGB values make an offset or row-order error visible.
    const BGRA: [u8; 16] = [11, 22, 33, 0, 44, 55, 66, 255, 77, 88, 99, 128, 100, 111, 122, 7];

    fn header(height: i32) -> [u8; HEADER_BYTES] {
        let mut h = [0; HEADER_BYTES];
        for (at, value) in [(0, 124_u32), (4, 2), (8, height as u32), (16, BITFIELDS), (20, 16), (56, SRGB)] {
            h[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        h[12..16].copy_from_slice(&[1, 0, 32, 0]);
        for (at, mask) in (40..56).step_by(4).zip(BGRA_MASKS) {
            h[at..at + 4].copy_from_slice(&mask.to_le_bytes());
        }
        h
    }

    fn pixels(h: &[u8; HEADER_BYTES]) -> Vec<u8> {
        let raw = [h.as_slice(), &BGRA].concat();
        let bitmap = PackedBgra::from_header(h, raw.len()).unwrap();
        let (w, h, result) = bitmap.decode(raw).unwrap();
        assert_eq!((w, h), (2, 2));
        result
    }

    #[test]
    fn packed_v5_bottom_up_bitmap_reads_pixels_immediately_after_the_header() {
        assert_eq!(pixels(&header(2)), [99, 88, 77, 128, 122, 111, 100, 7, 33, 22, 11, 0, 66, 55, 44, 255]);
    }

    #[test]
    fn packed_v5_top_down_bitmap_preserves_rows_and_alpha() {
        assert_eq!(pixels(&header(-2)), [33, 22, 11, 0, 66, 55, 44, 255, 99, 88, 77, 128, 122, 111, 100, 7]);
    }

    #[test]
    fn packed_v5_accepts_only_an_unambiguous_allocation_tail() {
        for height in [-2, 2] {
            let h = header(height);
            let original = [h.as_slice(), &BGRA].concat();
            for trailing in [4, 11] {
                let mut allocated = original.clone();
                allocated.resize(allocated.len() + trailing, 0xa5);
                let layout = PackedBgra::from_header(&h, allocated.len()).unwrap();
                let logical_len = layout.byte_len();
                assert_eq!(logical_len, original.len());
                let (_, _, recovered) = layout.decode(allocated[..logical_len].to_vec()).unwrap();
                assert_eq!(recovered, pixels(&h));
            }

            let masks: Vec<_> = BGRA_MASKS[..3].iter().flat_map(|mask| mask.to_le_bytes()).collect();
            let prefixed = [h.as_slice(), &masks, &BGRA].concat();
            assert!(PackedBgra::from_header(&h, prefixed.len()).is_none());
        }
    }

    #[test]
    fn other_v5_layouts_stay_with_the_existing_decoder() {
        let len = HEADER_BYTES + BGRA.len();
        let h = header(2);
        assert!(PackedBgra::from_header(&h, len - 1).is_none());
        assert!(PackedBgra::from_header(&h, len + 12).is_none());
        for (at, value) in [(4, 0), (8, i32::MAX as u32), (20, 4), (32, 1), (52, 0), (116, 4)] {
            let mut other = h;
            other[at..at + 4].copy_from_slice(&value.to_le_bytes());
            assert!(PackedBgra::from_header(&other, len).is_none(), "header byte {at}");
        }
    }
}
