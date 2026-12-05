//! Reading pixels out of a document without touching what the person sees: one layer rendered
//! alone over a rectangle, and the selection's coverage over a rectangle, each as a PNG.
//!
//! These are plain functions over a [`Document`], not commands: they change nothing, record no
//! history and need no active document, so a control surface can serve a request about any open
//! document without switching to it. The caller owns the file system (the desktop control
//! channel writes the bytes through its authorized write root).

use photocraft_codecs::{ChannelLayout, Format, Image};
use photocraft_compose::render;
use photocraft_doc::{BlendMode, Document, LayerId};
use photocraft_geom::Rect;

use crate::{EngineError, Result};

/// Most pixels one read may cover. A read allocates its whole rectangle at once, so a hostile
/// rectangle must fail here instead of aborting on allocation.
pub const MAX_READ_PIXELS: u64 = 1 << 26;

/// A rectangle of document pixels as PNG bytes.
#[derive(Debug)]
pub struct PngRead {
    /// The PNG file.
    pub png: Vec<u8>,
    /// The rectangle read, in document pixels. Pixels outside the canvas read as transparent (or
    /// as no coverage), so the PNG always has the size of this rectangle.
    pub rect: Rect,
}

fn bad(msg: impl Into<String>) -> EngineError {
    EngineError::Other(msg.into())
}

/// `area` when it is a non-empty rectangle of a readable size.
fn check_area(area: Rect) -> Result<Rect> {
    if area.is_empty() {
        return Err(bad("the rectangle to read is empty"));
    }
    let pixels = u64::from(area.width()) * u64::from(area.height());
    if pixels > MAX_READ_PIXELS {
        return Err(bad(format!("the rectangle to read has {pixels} pixels; the most one read returns is {MAX_READ_PIXELS}")));
    }
    Ok(area)
}

fn encode(width: u32, height: u32, layout: ChannelLayout, pixels: Vec<u8>) -> Result<Vec<u8>> {
    let image = Image::from_u8(width, height, layout, pixels).map_err(|e| bad(e.to_string()))?;
    photocraft_codecs::encode(&image, Format::Png, &Default::default()).map_err(|e| bad(e.to_string()))
}

/// Layer `id` rendered alone over `area`: its own pixels with its mask and effects, as 8-bit
/// RGBA, on a transparent background. Other layers, the selection and the layer's blend mode and
/// clipping do not take part, so the pixels are the layer's, not the composite's.
pub fn layer_png(doc: &Document, id: LayerId, area: Rect) -> Result<PngRead> {
    let area = check_area(area)?;
    let layer = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    let mut alone = layer.clone();
    alone.visible = true;
    alone.blend = if alone.is_group() { BlendMode::PassThrough } else { BlendMode::Normal };
    alone.clipped = false;
    let mut only = doc.clone();
    only.layers = vec![alone].into();
    only.selection = None;
    let rgba = render(&only, area).to_rgba8();
    Ok(PngRead { png: encode(rgba.width, rgba.height, ChannelLayout::Rgba, rgba.pixels)?, rect: area })
}

/// The selection's coverage over `area` as an 8-bit grayscale PNG (255 is fully selected).
/// A document with no selection is an error, not an empty mask: nothing selected and a selection
/// that covers nothing are different answers.
pub fn selection_png(doc: &Document, area: Rect) -> Result<PngRead> {
    let area = check_area(area)?;
    let selection = doc.selection.as_ref().ok_or_else(|| bad("there is no selection"))?;
    let coverage = selection.read_region(area);
    let channels = selection.channels().max(1);
    let gray: Vec<u8> = coverage.chunks(channels).map(|px| (px[0].clamp(0.0, 1.0) * 255.0 + 0.5) as u8).collect();
    Ok(PngRead { png: encode(area.width(), area.height(), ChannelLayout::Gray, gray)?, rect: area })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const DEPTHS: [u64; 3] = [8, 16, 32];

    fn session(depth: u64) -> crate::Session {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 40, "height": 30, "depth": depth, "mode": "rgb", "background": "transparent"})).unwrap();
        s
    }

    /// Paint the active layer: `f(x, y)` is each pixel's straight RGBA.
    fn paint(s: &mut crate::Session, f: impl Fn(i32, i32) -> [f32; 4]) {
        s.edit("setup", |doc, active| {
            let b = doc.bounds();
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            let fmt = surf.format();
            let mut data = Vec::new();
            for y in b.y0..b.y1 {
                for x in b.x0..b.x1 {
                    data.extend(photocraft_raster::from_rgba(&fmt, f(x, y)));
                }
            }
            surf.write_region(b, &data);
            Ok(())
        })
        .unwrap();
    }

    fn doc(s: &crate::Session) -> &Document {
        &s.active().unwrap().doc
    }

    fn active_id(s: &crate::Session) -> LayerId {
        s.active().unwrap().active_layer.unwrap()
    }

    /// Decode a PNG to `(width, height, channels, bytes)`.
    fn decode(png_bytes: &[u8]) -> (u32, u32, usize, Vec<u8>) {
        let decoder = png::Decoder::new(std::io::Cursor::new(png_bytes));
        let mut reader = decoder.read_info().unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        buf.truncate(info.buffer_size());
        (info.width, info.height, info.color_type.samples(), buf)
    }

    fn at(width: u32, channels: usize, bytes: &[u8], x: u32, y: u32) -> Vec<u8> {
        let i = (y as usize * width as usize + x as usize) * channels;
        bytes[i..i + channels].to_vec()
    }

    #[test]
    fn a_layer_reads_alone_at_the_rectangle_asked_for() {
        for depth in DEPTHS {
            let mut s = session(depth);
            // The lower layer is red on the left half; a second layer above it is blue everywhere.
            paint(&mut s, |x, _| if x < 20 { [1.0, 0.0, 0.0, 1.0] } else { [0.0; 4] });
            let lower = active_id(&s);
            s.execute("layer.new.layer", json!({})).unwrap();
            paint(&mut s, |_, _| [0.0, 0.0, 1.0, 1.0]);
            let rect = Rect::new(10, 5, 30, 15);
            let read = layer_png(doc(&s), lower, rect).unwrap();
            assert_eq!(read.rect, rect, "depth {depth}");
            let (w, h, channels, bytes) = decode(&read.png);
            assert_eq!((w, h, channels), (20, 10, 4), "depth {depth}: the size is the rectangle's");
            // Inside the red half it is red, past it transparent: the blue layer above is absent.
            assert_eq!(at(w, channels, &bytes, 2, 2), vec![255, 0, 0, 255], "depth {depth}");
            assert_eq!(at(w, channels, &bytes, 15, 2)[3], 0, "depth {depth}");
        }
    }

    #[test]
    fn a_rectangle_past_the_canvas_reads_transparent_there() {
        let mut s = session(8);
        paint(&mut s, |_, _| [0.0, 1.0, 0.0, 1.0]);
        let rect = Rect::new(30, 20, 60, 40);
        let (w, h, channels, bytes) = decode(&layer_png(doc(&s), active_id(&s), rect).unwrap().png);
        assert_eq!((w, h), (30, 20));
        assert_eq!(at(w, channels, &bytes, 2, 2), vec![0, 255, 0, 255]);
        assert_eq!(at(w, channels, &bytes, 25, 15)[3], 0);
    }

    #[test]
    fn reading_a_layer_leaves_the_document_alone() {
        let mut s = session(8);
        paint(&mut s, |_, _| [1.0, 1.0, 0.0, 1.0]);
        s.execute("layer.new.layer", json!({})).unwrap();
        let before = (s.active().unwrap().revision, s.active().unwrap().active_layer, doc(&s).layers.len());
        layer_png(doc(&s), doc(&s).layers[0].id, Rect::new(0, 0, 8, 8)).unwrap();
        let after = (s.active().unwrap().revision, s.active().unwrap().active_layer, doc(&s).layers.len());
        assert_eq!(before, after, "no edit, no new active layer, no extra layer");
    }

    #[test]
    fn a_selection_reads_as_coverage() {
        for depth in DEPTHS {
            let mut s = session(depth);
            s.execute("select.rect", json!({"x": 5, "y": 4, "width": 10, "height": 6})).unwrap();
            let read = selection_png(doc(&s), Rect::new(0, 0, 40, 30)).unwrap();
            let (w, h, channels, bytes) = decode(&read.png);
            assert_eq!((w, h, channels), (40, 30, 1), "depth {depth}: one gray byte per pixel");
            assert_eq!(at(w, channels, &bytes, 8, 6), vec![255], "depth {depth}: inside is fully selected");
            assert_eq!(at(w, channels, &bytes, 2, 2), vec![0], "depth {depth}: outside is not selected");
        }
    }

    #[test]
    fn nothing_selected_is_an_error_not_an_empty_mask() {
        let s = session(8);
        let error = selection_png(doc(&s), Rect::new(0, 0, 10, 10)).unwrap_err().to_string();
        assert!(error.contains("no selection"), "{error}");
    }

    #[test]
    fn bad_requests_are_errors_not_panics() {
        let s = session(8);
        assert!(layer_png(doc(&s), active_id(&s), Rect::new(5, 5, 5, 9)).is_err(), "an empty rectangle");
        assert!(layer_png(doc(&s), active_id(&s), Rect::new(0, 0, 1 << 20, 1 << 20)).is_err(), "a rectangle too large to read");
        assert!(layer_png(doc(&s), LayerId(u64::MAX), Rect::new(0, 0, 4, 4)).is_err(), "a layer that is not there");
    }
}
