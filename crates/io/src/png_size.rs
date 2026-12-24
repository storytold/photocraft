//! The words a PNG over the decoder's size limits is refused with (#23713): its size and the
//! limit it is over, instead of the codec's "limit exceeded: N pixels exceed max M".

use photocraft_codecs::{self as codecs, CodecError};

use crate::IoError;

/// `e` as the size refusal for `bytes` when it is the codec refusing the PNG for its size under
/// `limits` (the sides and pixel count its header declares are over them); any other error as
/// it is.
pub(crate) fn refusal(bytes: &[u8], limits: &codecs::Limits, e: IoError) -> IoError {
    if !matches!(e, IoError::Codec(CodecError::LimitExceeded(_))) {
        return e;
    }
    let Some((w, h)) = codecs::png_probe::declared_dimensions(bytes) else { return e };
    let size = format!("{} × {} px", grouped(u64::from(w)), grouped(u64::from(h)));
    if w > limits.max_width || h > limits.max_height {
        let side = if limits.max_width == limits.max_height {
            format!("{} px a side", grouped(u64::from(limits.max_width)))
        } else {
            format!("{} × {} px", grouped(u64::from(limits.max_width)), grouped(u64::from(limits.max_height)))
        };
        return IoError::Unsupported(format!("this PNG is {size}; PhotoCraft opens PNGs up to {side}"));
    }
    let pixels = u64::from(w).saturating_mul(u64::from(h));
    if pixels <= limits.max_pixels {
        return e;
    }
    // The limit is on the pixel count, so both counts are given in pixels: next to the image's
    // sides alone, "1,073,741,824 px" read as far more than a 32,000 × 39,000 px image
    // (storytold/artcraft#3123).
    let square = limits.max_pixels.isqrt();
    let example =
        if square.saturating_mul(square) == limits.max_pixels { format!(", for example {} × {} px", grouped(square), grouped(square)) } else { String::new() };
    IoError::Unsupported(format!(
        "this PNG is {size}, {} pixels in total ({}); PhotoCraft opens PNGs of up to {} pixels in total ({}{example})",
        grouped(pixels),
        amount(pixels),
        grouped(limits.max_pixels),
        amount(limits.max_pixels),
    ))
}

/// `n` with its thousands separated by commas.
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// A pixel count in gigapixels, or megapixels under one gigapixel.
fn amount(pixels: u64) -> String {
    let p = pixels as f64;
    if p >= 1e9 { format!("{:.2} gigapixels", p / 1e9) } else { format!("{:.1} megapixels", p / 1e6) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_are_grouped_in_thousands() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1000), "1,000");
        assert_eq!(grouped(47_000), "47,000");
        assert_eq!(grouped(1 << 30), "1,073,741,824");
        assert_eq!(grouped(u64::MAX), "18,446,744,073,709,551,615");
    }

    #[test]
    fn other_errors_and_files_within_the_limits_keep_their_error() {
        let limits = codecs::Limits::default();
        let other = refusal(b"not a png", &limits, IoError::Codec(CodecError::LimitExceeded("x".into())));
        assert!(matches!(other, IoError::Codec(CodecError::LimitExceeded(_))), "{other}");
        let cancelled = refusal(b"not a png", &limits, IoError::Cancelled);
        assert!(matches!(cancelled, IoError::Cancelled));
        // A 64 × 64 PNG header, within every limit: a limit error it hits is not about its size,
        // so it passes through unchanged.
        let mut small = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        small.extend_from_slice(&64u32.to_be_bytes());
        small.extend_from_slice(&64u32.to_be_bytes());
        small.extend_from_slice(&[8, 0, 0, 0, 0]);
        assert_eq!(codecs::png_probe::declared_dimensions(&small), Some((64, 64)));
        let within = refusal(&small, &limits, IoError::Codec(CodecError::LimitExceeded("memory".into())));
        assert!(matches!(&within, IoError::Codec(CodecError::LimitExceeded(m)) if m == "memory"), "{within}");
    }
}
