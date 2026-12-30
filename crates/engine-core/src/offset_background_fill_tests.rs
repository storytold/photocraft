//! #31290: Offset with transparent undefined areas gives the Background the background colour there.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::Session;

const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 40, y1: 20 };
const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

/// A document whose Background has another colour in every pixel, with blue as the background colour.
fn session(mode: &str, depth: u32) -> Session {
    session_with(mode, depth, |_| ())
}

/// [`session`] with the Background's surface changed by `prepare` before it gets its pixels.
fn session_with(mode: &str, depth: u32, prepare: fn(&mut Surface)) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 20, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    s.edit("pattern", |doc, _| {
        let surface = doc.background_mut().unwrap().surface_mut().unwrap();
        prepare(surface);
        for (x, y) in pixels() {
            let px = photocraft_raster::from_rgba(&surface.format(), [x as f32 / 51.0, y as f32 / 51.0, 0.2, 1.0]);
            surface.write_pixel(x, y, &px);
        }
        Ok(())
    })
    .unwrap();
    s.tools.background = BLUE;
    s
}

fn pixels() -> impl Iterator<Item = (i32, i32)> {
    (0..20).flat_map(|y| (0..40).map(move |x| (x, y)))
}

fn offset(s: &mut Session, horizontal: i32, vertical: i32) {
    s.execute("filter.other.offset", json!({"horizontal": horizontal, "vertical": vertical, "undefinedAreas": "transparent"})).unwrap();
}

fn background(s: &Session) -> Surface {
    s.active().unwrap().doc.background().unwrap().surface().unwrap().clone()
}

#[test]
fn the_uncovered_part_takes_the_background_colour() {
    for (dx, dy) in [(5, 0), (-3, 2), (0, -7), (40, 0), (12, -90)] {
        let mut s = session("rgb", 8);
        let before = background(&s);
        offset(&mut s, dx, dy);
        let after = background(&s);
        for (x, y) in pixels() {
            let want = if CANVAS.contains(x - dx, y - dy) { before.rgba(x - dx, y - dy) } else { BLUE };
            assert_eq!(after.rgba(x, y), want, "offset {dx} / {dy}, at ({x}, {y})");
        }
    }
}

/// Also on a Background without an alpha channel, as an opened photo has it.
#[test]
fn a_soft_selection_mixes_the_colour_in() {
    let without_alpha = |surface: &mut Surface| *surface = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, false));
    let kinds: [fn(&mut Surface); 2] = [|_| (), without_alpha];
    for prepare in kinds {
        let mut s = session_with("rgb", 32, prepare);
        let before = background(&s);
        let alpha = before.format().alpha;
        s.edit("select", |doc, _| {
            let mut selection = Surface::new(PixelFormat::GRAY8);
            selection.fill_rect(CANVAS, &[0.6]);
            doc.selection = Some(selection);
            Ok(())
        })
        .unwrap();
        offset(&mut s, 6, 4);
        let after = background(&s);
        for (x, y) in pixels() {
            let moved = if CANVAS.contains(x - 6, y - 4) { before.rgba(x - 6, y - 4) } else { BLUE };
            let (own, got) = (before.rgba(x, y), after.rgba(x, y));
            assert!((0..4).all(|c| (got[c] - (own[c] * 0.4 + moved[c] * 0.6)).abs() < 1e-4), "alpha {alpha}, ({x}, {y}): {got:?}");
        }
    }
}

/// A translucent colour goes over what was there, with a selection of everything as without one.
#[test]
fn a_translucent_colour_goes_over_the_old_pixels() {
    let without_alpha = |surface: &mut Surface| *surface = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::F32, false));
    let kinds: [fn(&mut Surface); 2] = [|_| (), without_alpha];
    for prepare in kinds {
        for selected in [false, true] {
            let mut s = session_with("rgb", 32, prepare);
            s.tools.background = [0.0, 0.0, 1.0, 0.5];
            let before = background(&s);
            if selected {
                s.execute("select.all", json!({})).unwrap();
            }
            offset(&mut s, 6, 0);
            let after = background(&s);
            for (x, y) in pixels().filter(|(x, _)| *x < 6) {
                let (old, got) = (before.rgba(x, y), after.rgba(x, y));
                assert!((0..3).all(|c| (got[c] - (old[c] + BLUE[c]) / 2.0).abs() < 1e-4), "selected {selected}, ({x}, {y}): {got:?} over {old:?}");
            }
        }
    }
}

/// A selection that goes past the canvas gives the Background no pixels there.
#[test]
fn nothing_is_filled_past_the_canvas() {
    let without_alpha = |surface: &mut Surface| *surface = Surface::new(PixelFormat::new(ColorMode::Rgb, SampleType::U8, false));
    let mut s = session_with("rgb", 8, without_alpha);
    let bounds = background(&s).content_bounds();
    s.edit("select", |doc, _| {
        let mut selection = Surface::new(PixelFormat::GRAY8);
        selection.fill_rect(Rect::new(-300, -10, 60, 30), &[1.0]);
        doc.selection = Some(selection);
        Ok(())
    })
    .unwrap();
    offset(&mut s, 400, 0);
    let after = background(&s);
    assert_eq!((after.content_bounds(), after.rgba(3, 3)), (bounds, BLUE));
}

/// The colour is converted as Clear converts it, in every mode the Background can have.
#[test]
fn other_modes_get_the_colour_that_clear_gives() {
    for (mode, depth) in [("grayscale", 8), ("cmyk", 8), ("lab", 16), ("rgb", 16), ("grayscale", 32)] {
        let (mut s, mut cleared) = (session(mode, depth), session(mode, depth));
        offset(&mut s, 5, 0);
        cleared.execute("select.rect", json!({"x": 0, "y": 0, "width": 5, "height": 20})).unwrap();
        cleared.execute("edit.clear", json!({})).unwrap();
        assert_eq!(background(&s).pixel(2, 9), background(&cleared).pixel(2, 9), "{mode}, {depth} bits");
    }
}

#[test]
fn a_repeat_uses_the_colour_of_the_moment() {
    let mut s = session("rgb", 8);
    offset(&mut s, 5, 0);
    s.tools.background = [0.0, 1.0, 0.0, 1.0];
    s.execute("filter.lastFilter", Value::Null).unwrap();
    let after = background(&s);
    assert_eq!((after.rgba(2, 3), after.rgba(7, 3)), ([0.0, 1.0, 0.0, 1.0], BLUE));
}
