//! Windows clipboard paste for CorelDRAW's vector artwork.
use craft::metafile::{self, Item, Seg};
use craft::platform::clipboard::{Clipboard, EMF, SystemClipboard};
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};

pub(super) fn read_image() -> Option<(u32, u32, Vec<u8>)> {
    let mut clipboard = Clipboard::new(SystemClipboard::new());
    let corel =
        clipboard.formats().iter().any(|name| matches!(name.as_str(), "Corel 64-bit Presentation Exchange Data" | "Corel 32-bit Presentation Exchange Data"));
    if !corel {
        return None;
    }
    let source = clipboard.read(&[EMF]).ok()??;
    rasterize(&source.data)
}

fn rasterize(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let picture = metafile::parse(bytes).ok()?;
    // Incomplete or unsupported artwork falls through to the existing bitmap paste.
    if picture.truncated
        || picture.skipped_records != 0
        || picture.dropped_images != 0
        || picture.ignored_clips != 0
        || picture.unplayed_raster_ops != 0
        || !picture.width.is_finite()
        || !picture.height.is_finite()
        || picture.width <= 0.0
        || picture.height <= 0.0
    {
        return None;
    }
    let scale = (96.0_f32 / 72.0).min(4096.0 / picture.width.max(picture.height));
    let width = (picture.width * scale).ceil() as u32;
    let height = (picture.height * scale).ceil() as u32;
    let mut image = Pixmap::new(width, height)?;
    let transform = Transform::from_scale(scale, scale);
    for item in &picture.items {
        let Item::Path { segs, fill, stroke, line, even_odd, region, clips, .. } = item else { return None };
        if region.is_some() || !clips.is_empty() {
            return None;
        }
        let mut builder = PathBuilder::new();
        for seg in segs {
            match *seg {
                Seg::Move(x, y) => builder.move_to(x, y),
                Seg::Line(x, y) => builder.line_to(x, y),
                Seg::Cubic(x1, y1, x2, y2, x, y) => builder.cubic_to(x1, y1, x2, y2, x, y),
                Seg::Close => builder.close(),
            }
        }
        let Some(path) = builder.finish() else { continue };
        let paint = |[r, g, b, a]: [u8; 4]| {
            let mut paint = Paint::default();
            paint.set_color_rgba8(r, g, b, a);
            paint
        };
        if let Some(color) = fill {
            let rule = if *even_odd { FillRule::EvenOdd } else { FillRule::Winding };
            image.fill_path(&path, &paint(*color), rule, transform, None);
        }
        if let Some((color, width)) = stroke {
            let dash = if line.dash.is_empty() {
                None
            } else {
                let mut pattern = line.dash.clone();
                if !pattern.len().is_multiple_of(2) {
                    pattern.extend_from_slice(&line.dash);
                }
                Some(tiny_skia::StrokeDash::new(pattern, 0.0)?)
            };
            let dashed_path;
            let stroke_path = if let Some(dash) = dash {
                dashed_path = path.dash(&dash, tiny_skia::PathStroker::compute_resolution_scale(&transform))?;
                &dashed_path
            } else {
                &path
            };
            let style = Stroke {
                width: *width,
                line_cap: match line.cap {
                    metafile::Cap::Round => tiny_skia::LineCap::Round,
                    metafile::Cap::Square => tiny_skia::LineCap::Square,
                    metafile::Cap::Flat => tiny_skia::LineCap::Butt,
                },
                line_join: match line.join {
                    metafile::Join::Round => tiny_skia::LineJoin::Round,
                    metafile::Join::Bevel => tiny_skia::LineJoin::Bevel,
                    metafile::Join::Miter => tiny_skia::LineJoin::Miter,
                },
                miter_limit: line.miter_limit,
                dash: None,
            };
            image.stroke_path(stroke_path, &paint(*color), &style, transform, None);
        }
    }
    let mut rgba = Vec::with_capacity(image.data().len());
    for pixel in image.pixels() {
        let color = pixel.demultiply();
        rgba.extend_from_slice(&[color.red(), color.green(), color.blue(), color.alpha()]);
    }
    rgba.as_chunks::<4>().0.iter().any(|pixel| pixel[3] != 0).then_some((width, height, rgba))
}
