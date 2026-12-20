//! Pixel-only document previews shared by desktop and headless automation.

use photocraft_doc::Document;

use crate::error::{AutomationErrorCode, EngineError, Result};

/// Maximum PNG bytes before base64 expansion (leaves room for JSON/MCP metadata).
pub const MAX_PNG_BYTES: usize = 5 << 20;
/// Maximum requested preview edge. Zero still requests full size, within this ceiling.
pub const MAX_PREVIEW_SIDE: u32 = 2048;
/// Maximum source pixels processed by a document automation preview.
pub const MAX_RENDER_SOURCE_PIXELS: u64 = 64 << 20;

fn budget(message: String) -> EngineError {
    EngineError::Automation { code: AutomationErrorCode::BudgetExceeded, message }
}

/// Check before the compositor runs. Oversized requests fail rather than silently downscale.
pub fn check_preview(width: u32, height: u32, max_side: u32) -> Result<()> {
    if width == 0 || height == 0 {
        return Err(EngineError::Automation {
            code: AutomationErrorCode::InvalidParameters,
            message: "automation preview requires nonzero document dimensions".into(),
        });
    }
    if u64::from(width) * u64::from(height) > MAX_RENDER_SOURCE_PIXELS {
        return Err(budget(format!("automation preview source exceeds {MAX_RENDER_SOURCE_PIXELS} pixels")));
    }
    let side = if max_side == 0 { width.max(height) } else { max_side };
    if side > MAX_PREVIEW_SIDE {
        return Err(budget(format!("automation preview side exceeds {MAX_PREVIEW_SIDE} pixels")));
    }
    Ok(())
}

/// Check before base64 encoding or writing a rendered PNG.
pub fn check_png(bytes: usize) -> Result<()> {
    if bytes > MAX_PNG_BYTES {
        return Err(budget(format!("automation PNG exceeds {MAX_PNG_BYTES} bytes")));
    }
    Ok(())
}

/// CPU composite as PNG, scaled down to fit `max_side` (zero = full size).
/// Automation callers should check [`check_preview`] and [`check_png`] around this operation.
pub fn render_png(doc: &Document, max_side: u32) -> Result<Vec<u8>> {
    let side = if max_side == 0 { doc.size.width.max(doc.size.height) } else { max_side };
    let img = photocraft_compose::thumbnail(doc, side.max(1));
    let image = photocraft_codecs::Image::from_u8(img.width, img.height, photocraft_codecs::ChannelLayout::Rgba, img.pixels)
        .map_err(|error| EngineError::Other(error.to_string()))?;
    photocraft_codecs::encode(&image, photocraft_codecs::Format::Png, &Default::default()).map_err(|error| EngineError::Other(error.to_string()))
}
