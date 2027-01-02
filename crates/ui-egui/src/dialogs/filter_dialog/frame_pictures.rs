//! #31595: the small picture before each design in Picture Frame's Frame list, drawn by the renderer the filter
//! itself uses.

use craft::ui::list::ThumbAspect;
use craft::ui::patterns::form_dialogs::Param;
use craft::ui::primitives::ContentPainterCx;
use craft::ui::primitives::textures::TextureCache;
use egui::{Color32, ColorImage, Pos2, Rect, pos2};
use photocraft_algo::render2::{self, FRAME_STYLES, FrameSpec};
use photocraft_color::PixelFormat;
use photocraft_raster::Surface;

/// The size of a picture in pixels: about twice what a list row shows, so it stays sharp on a dense display.
const WIDTH: i32 = 64;
const HEIGHT: i32 = 48;
/// A bevelled frame or a line box, which the list shows whole. The other designs are ornaments.
fn is_whole_frame(index: usize) -> bool {
    FRAME_STYLES[index].starts_with("bevel") || FRAME_STYLES[index].starts_with("lineBox")
}

/// Picture Frame's Frame row with a picture before every design; any other row as it is. The designs' names and the
/// stored value stay as they are.
pub(crate) fn design_row(command: &str, p: Param) -> Param {
    if command == photocraft_engine::render_cmds::PICTURE_FRAME && p.key == "frame" { p.option_pictures(ThumbAspect::new(4, 3), paint) } else { p }
}

fn paint(id: &str, cx: &ContentPainterCx, rect: Rect) {
    let Some(index) = FRAME_STYLES.iter().position(|name| *name == id) else { return };
    #[cfg(test)]
    PAINTED.with_borrow_mut(|seen| seen.push(id.to_owned()));
    let texture = TextureCache::texture(cx.painter.ctx(), ("picture-frame-design", index), || image(index));
    cx.picture(texture, rect, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), 0.0);
}

#[cfg(test)]
thread_local! {
    /// The designs whose picture was painted on this thread, in order.
    pub(crate) static PAINTED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The picture of the design `id` on white paper, or none for a name that is no design.
#[cfg(test)]
pub(crate) fn picture(id: &str) -> Option<ColorImage> {
    FRAME_STYLES.iter().position(|name| *name == id).map(image)
}

/// A frame or line box is shown whole. An ornament design shows its top-left corner at three times the scale, where
/// a whole frame would leave its ornaments a pixel or two each.
fn image(index: usize) -> ColorImage {
    let frame = index as u32 + 1;
    let (spec, canvas) = if is_whole_frame(index) {
        (FrameSpec { frame, margin: 6.0, size: 70.0, thickness: 60.0, ..FrameSpec::default() }, photocraft_geom::Rect::new(0, 0, WIDTH, HEIGHT))
    } else {
        (
            FrameSpec { frame, margin: 3.0, size: 100.0, arrangement: 40.0, lines: 2, thickness: 40.0, ..FrameSpec::default() },
            photocraft_geom::Rect::new(0, 0, WIDTH * 3, HEIGHT * 3),
        )
    };
    let shown = photocraft_geom::Rect::new(0, 0, WIDTH, HEIGHT);
    let mut surface = Surface::new(PixelFormat::RGBA8);
    render2::composite(&mut surface, &render2::picture_frame(&spec, canvas), shown, None);
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let pixels = surface
        .read_region(shown)
        .as_chunks::<4>()
        .0
        .iter()
        .map(|px| {
            // Over white.
            let over = |v: f32| byte(v * px[3] + (1.0 - px[3]));
            Color32::from_rgb(over(px[0]), over(px[1]), over(px[2]))
        })
        .collect();
    ColorImage::new([WIDTH as usize, HEIGHT as usize], pixels)
}

#[cfg(test)]
mod tests;
