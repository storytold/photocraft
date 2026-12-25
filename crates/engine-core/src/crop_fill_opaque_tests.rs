//! #28489: a synthesising crop extends a layer of fully opaque and fully transparent pixels with
//! fully opaque ones, so what is below the layer doesn't show through the new area.
//!
//! The measured scene at a fifth of its size: a Background, an active layer of four coloured blocks
//! with transparency around them, the frame grown to the right by a quarter, or turned.

use photocraft_doc::{Layer, LayerId};
use photocraft_geom::Rect;
use photocraft_raster::{Surface, from_rgba};
use serde_json::{Value, json};

use crate::Session;

const BLOCKS: Rect = Rect::new(20, 15, 60, 45);
/// The canvas the straight frame adds.
const STRIP: Rect = Rect::new(80, 0, 100, 60);
/// A corner the turned frame uncovers.
const CORNER: Rect = Rect::new(0, 0, 4, 4);

/// A document of `depth` bits with the Background in `below` and an active layer `paint` draws.
fn scene(depth: u32, below: [f32; 4], paint: impl FnOnce(&mut Surface)) -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 80, "height": 60, "depth": depth, "background": "white"})).unwrap();
    let id = s
        .edit("Layer", |doc, active| {
            let fmt = doc.pixel_format();
            let canvas = doc.bounds();
            doc.background_mut().unwrap().surface_mut().unwrap().fill_rect(canvas, &from_rgba(&fmt, below));
            let mut layer = Layer::raster("Active", fmt);
            paint(layer.surface_mut().unwrap());
            let id = layer.id;
            doc.layers.push(layer);
            *active = Some(id);
            Ok(id)
        })
        .unwrap();
    (s, id)
}

fn blocks(surf: &mut Surface, alpha: f32) {
    let fmt = surf.format();
    let (cx, cy) = (40, 30);
    for (r, [red, green, blue]) in [
        (Rect::new(BLOCKS.x0, BLOCKS.y0, cx, cy), [1.0, 0.0, 0.0]),
        (Rect::new(cx, BLOCKS.y0, BLOCKS.x1, cy), [0.0, 1.0, 0.0]),
        (Rect::new(BLOCKS.x0, cy, cx, BLOCKS.y1), [0.0, 0.0, 1.0]),
        (Rect::new(cx, cy, BLOCKS.x1, BLOCKS.y1), [1.0, 1.0, 0.0]),
    ] {
        surf.fill_rect(r, &from_rgba(&fmt, [red, green, blue, alpha]));
    }
}

fn frames() -> [(Value, Rect); 2] {
    [
        (json!({"x": 0, "y": 0, "width": 100, "height": 60, "contentAware": true}), STRIP),
        (json!({"x": 0, "y": 0, "width": 80, "height": 60, "angle": 10, "contentAware": true}), CORNER),
    ]
}

fn surface(s: &Session, id: LayerId) -> &Surface {
    s.active().unwrap().doc.layer(id).unwrap().surface().unwrap()
}

fn alphas(surf: &Surface, area: Rect) -> Vec<f32> {
    (area.y0..area.y1).flat_map(|y| (area.x0..area.x1).map(move |x| (x, y))).map(|(x, y)| surf.rgba(x, y)[3]).collect()
}

#[test]
fn a_layer_with_hard_edges_is_extended_with_opaque_pixels() {
    for depth in [8, 32] {
        for (frame, area) in frames() {
            let what = format!("{depth} bit, {frame}");
            let composite = |below| {
                let (mut s, id) = scene(depth, below, |surf| blocks(surf, 1.0));
                s.execute("image.crop", frame.clone()).unwrap();
                assert!(alphas(surface(&s, id), area).iter().all(|a| *a == 1.0), "{what}: the new area is opaque");
                photocraft_compose::render(&s.active().unwrap().doc, area).px.clone()
            };
            assert_eq!(composite([1.0, 0.5, 0.0, 1.0]), composite([0.0, 0.5, 0.5, 1.0]), "{what}: the Background doesn't show through");
        }
    }
}

/// A line too thin to copy patches from takes the fill's fallback. That is opaque in the line's own
/// colour, not darkened by the transparency around it.
#[test]
fn a_thin_line_is_extended_in_its_own_colour() {
    for (frame, area) in frames() {
        let (mut s, id) = scene(8, [1.0; 4], |surf| {
            let px = from_rgba(&surf.format(), [1.0, 0.0, 0.0, 1.0]);
            surf.fill_rect(Rect::new(0, 30, 80, 32), &px);
        });
        s.execute("image.crop", frame.clone()).unwrap();
        let surf = surface(&s, id);
        for y in area.y0..area.y1 {
            for x in area.x0..area.x1 {
                let px = surf.rgba(x, y);
                assert!(px[3] == 1.0 && px[0] > 0.9 && px[1] < 0.1 && px[2] < 0.1, "{frame}: ({x}, {y}) = {px:?}");
            }
        }
    }
}

/// Partly transparent content wasn't measured: its extension isn't made opaque.
#[test]
fn a_partly_transparent_layer_keeps_a_partly_transparent_extension() {
    for (frame, area) in frames() {
        let (mut s, id) = scene(8, [1.0; 4], |surf| blocks(surf, 0.5));
        s.execute("image.crop", frame.clone()).unwrap();
        assert!(alphas(surface(&s, id), area).iter().all(|a| *a > 0.1 && *a < 0.9), "{frame}");
    }
}

/// Partly transparent pixels the new area can't be made from don't count: past a turned frame, or
/// past the old canvas where the strip is filled over them.
#[test]
fn soft_pixels_out_of_reach_keep_the_extension_opaque() {
    let turned = json!({"x": 0, "y": 0, "width": 60, "height": 60, "angle": 10, "contentAware": true});
    for (frame, area, soft) in [(turned, CORNER, Rect::new(74, 50, 78, 54)), (frames()[0].0.clone(), STRIP, Rect::new(88, 20, 92, 24))] {
        let (mut s, id) = scene(8, [1.0; 4], |surf| {
            blocks(surf, 1.0);
            let px = from_rgba(&surf.format(), [1.0, 0.0, 0.0, 0.5]);
            surf.fill_rect(soft, &px);
        });
        s.execute("image.crop", frame.clone()).unwrap();
        assert!(alphas(surface(&s, id), area).iter().all(|a| *a == 1.0), "{frame}");
    }
}
