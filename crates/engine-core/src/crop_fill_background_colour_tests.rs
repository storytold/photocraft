//! #28485: with a pixel layer active, a synthesising crop fills that layer alone; the Background's
//! new area holds the background colour, as after a plain crop.
//!
//! The measured scene at a fifth of its size: a striped Background, an active layer of four coloured
//! blocks, magenta as the background colour, the frame grown to the right by a quarter.

use photocraft_doc::{Document, Layer, LayerId};
use photocraft_geom::Rect;
use photocraft_raster::from_rgba;
use serde_json::{Value, json};

use crate::Session;

const MAGENTA: [f32; 4] = [1.0, 0.0, 1.0, 1.0];
const ORANGE: [f32; 4] = [1.0, 0.5, 0.0, 1.0];
const TEAL: [f32; 4] = [0.0, 0.5, 0.5, 1.0];
const BLOCKS: Rect = Rect::new(20, 15, 60, 45);
/// The canvas the straight frame adds.
const STRIP: Rect = Rect::new(80, 0, 100, 60);

/// The striped Background alone.
fn striped() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 80, "height": 60, "background": "white"})).unwrap();
    s.execute("tools.setColors", json!({"background": "#ff00ff"})).unwrap();
    let id = s
        .edit("Stripes", |doc, _| {
            let fmt = doc.pixel_format();
            let bg = doc.background_mut().unwrap();
            for i in 0..15 {
                let stripe = Rect::new(0, i * 4, 80, i * 4 + 4);
                bg.surface_mut().unwrap().fill_rect(stripe, &from_rgba(&fmt, if i % 2 == 0 { ORANGE } else { TEAL }));
            }
            Ok(bg.id)
        })
        .unwrap();
    (s, id)
}

/// The striped Background and the active layer of blocks, which `edit` can change.
fn blocks(edit: impl FnOnce(&mut Document, LayerId)) -> (Session, LayerId, LayerId) {
    let (mut s, bg) = striped();
    let id = s
        .edit("Blocks", |doc, active| {
            let fmt = doc.pixel_format();
            let mut layer = Layer::raster("Blocks", fmt);
            let (cx, cy) = (40, 30);
            for (r, color) in [
                (Rect::new(BLOCKS.x0, BLOCKS.y0, cx, cy), [1.0, 0.0, 0.0, 1.0]),
                (Rect::new(cx, BLOCKS.y0, BLOCKS.x1, cy), [0.0, 1.0, 0.0, 1.0]),
                (Rect::new(BLOCKS.x0, cy, cx, BLOCKS.y1), [0.0, 0.0, 1.0, 1.0]),
                (Rect::new(cx, cy, BLOCKS.x1, BLOCKS.y1), [1.0, 1.0, 0.0, 1.0]),
            ] {
                layer.surface_mut().unwrap().fill_rect(r, &from_rgba(&fmt, color));
            }
            let id = layer.id;
            doc.layers.push(layer);
            edit(doc, id);
            *active = Some(id);
            Ok(id)
        })
        .unwrap();
    (s, bg, id)
}

/// Puts the top layer `id` in a group that `edit` can change.
fn group_around(doc: &mut Document, id: LayerId, edit: impl FnOnce(&mut Layer)) {
    let layer = doc.layers.pop().unwrap();
    assert_eq!(layer.id, id);
    let mut group = Layer::group("Group", vec![layer]);
    edit(&mut group);
    doc.layers.push(group);
}

fn grown() -> Value {
    json!({"x": 0, "y": 0, "width": 100, "height": 60})
}

fn turned() -> Value {
    json!({"x": 0, "y": 0, "width": 80, "height": 60, "angle": 10})
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn crop(s: &mut Session, mut frame: Value, aware: bool) {
    frame["contentAware"] = json!(aware);
    s.execute("image.crop", frame).unwrap();
}

fn step(s: &Session) -> Option<&str> {
    s.active().unwrap().history.undo_label()
}

/// How many pixels of `id` inside `area` are the background colour.
fn magenta(s: &Session, id: LayerId, area: Rect) -> usize {
    let surf = doc(s).layer(id).unwrap().surface().unwrap();
    let is_magenta = |x, y| surf.rgba(x, y).iter().zip(MAGENTA).all(|(a, b)| (a - b).abs() < 0.02);
    (area.y0..area.y1).flat_map(|y| (area.x0..area.x1).map(move |x| (x, y))).filter(|&(x, y)| is_magenta(x, y)).count()
}

#[test]
fn the_background_takes_the_background_colour_below_a_synthesised_layer() {
    for hidden in [false, true] {
        for (frame, area) in [(grown(), STRIP), (turned(), Rect::new(0, 0, 4, 4))] {
            let (mut s, bg, active) = blocks(|doc, _| doc.background_mut().unwrap().visible = !hidden);
            let before = doc(&s).clone();
            crop(&mut s, frame.clone(), false);
            let plain = doc(&s).clone();
            s.execute("edit.undo", json!({})).unwrap();
            let past = s.active().unwrap().history.past_len();

            crop(&mut s, frame.clone(), true);
            let what = format!("Background hidden {hidden}, {frame}");
            assert_eq!(magenta(&s, bg, area), (area.width() * area.height()) as usize, "{what}: the new area is the background colour");
            assert_eq!(doc(&s).layer(bg), plain.layer(bg), "{what}: the Background is the plain crop's");
            let surf = doc(&s).layer(active).unwrap().surface().unwrap();
            assert!(surf.rgba(area.x0 + 1, area.y0 + 1)[3] > 0.9, "{what}: the active layer is synthesised");
            if area == STRIP {
                assert_eq!(surf.content_bounds(), Rect::new(BLOCKS.x0, 0, STRIP.x1, STRIP.y1), "{what}");
            }
            assert_eq!(step(&s), Some("Content-aware Crop"), "{what}");
            assert_eq!(s.active().unwrap().history.past_len(), past + 1, "{what}: one step");
            s.execute("edit.undo", json!({})).unwrap();
            assert_eq!(doc(&s), &before, "{what}: undo restores everything");
        }
    }
}

#[test]
fn a_lone_background_is_still_synthesised() {
    for (frame, area) in [(grown(), STRIP), (turned(), Rect::new(0, 0, 80, 60))] {
        let (mut s, bg) = striped();
        crop(&mut s, frame.clone(), true);
        assert_eq!(magenta(&s, bg, area), 0, "{frame}");
        assert_eq!(step(&s), Some("Content-aware Crop"), "{frame}");
    }
}

/// Active layers that weren't measured leave the fill to the Background, as before.
#[test]
fn unmeasured_active_layers_leave_the_fill_to_the_background() {
    type Edit = fn(&mut Document, LayerId);
    let cases: [(&str, Edit); 4] = [
        ("hidden", |doc, id| doc.layer_mut(id).unwrap().visible = false),
        ("locked", |doc, id| assert!(doc.layer_mut(id).unwrap().locks.set("pixels", true))),
        ("empty", |doc, id| doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(BLOCKS, &[0.0; 4])),
        // Nothing inside the frame to sample, but pixels past the canvas in the area it adds.
        ("only past the canvas", |doc, id| {
            let fmt = doc.pixel_format();
            let surf = doc.layer_mut(id).unwrap().surface_mut().unwrap();
            surf.fill_rect(BLOCKS, &[0.0; 4]);
            surf.fill_rect(Rect::new(85, 10, 95, 20), &from_rgba(&fmt, TEAL));
        }),
    ];
    for (case, edit) in cases {
        for (frame, area) in [(grown(), STRIP), (turned(), Rect::new(0, 0, 4, 4))] {
            let (mut s, bg, _) = blocks(edit);
            crop(&mut s, frame.clone(), true);
            let what = format!("{case}, {frame}");
            assert_eq!(magenta(&s, bg, area), 0, "{what}: the Background is synthesised");
            let surf = doc(&s).layer(bg).unwrap().surface().unwrap();
            for y in area.y0..area.y1 {
                for x in area.x0..area.x1 {
                    assert!(surf.rgba(x, y)[3] > 0.9, "{what}: the Background is opaque at ({x},{y})");
                }
            }
            assert_eq!(step(&s), Some("Content-aware Crop"), "{what}");
        }
    }
}

/// Plain groups around the active layer don't change its look: it alone is filled.
#[test]
fn a_layer_in_a_plain_group_takes_the_fill_alone() {
    for blend in [photocraft_doc::BlendMode::PassThrough, photocraft_doc::BlendMode::Normal] {
        let (mut s, bg, active) = blocks(|doc, id| {
            group_around(doc, id, |_| {});
            doc.layers.last_mut().unwrap().blend = blend;
        });
        crop(&mut s, grown(), true);
        assert_eq!(magenta(&s, bg, STRIP), (STRIP.width() * STRIP.height()) as usize, "{blend:?}: the new area is the background colour");
        let surf = doc(&s).layer(active).unwrap().surface().unwrap();
        assert!(surf.rgba(STRIP.x0 + 1, STRIP.y0 + 1)[3] > 0.9, "{blend:?}: the active layer is synthesised");
    }
}

/// An active layer that is translucent, blended, masked, clipped, has Blend If, excluded channels,
/// effects or advanced blending options, or sits in a frame or an artboard wasn't measured either:
/// the Background's new strip is synthesised and the active layer is filled too, as before.
#[test]
fn translucent_blended_or_masked_active_layers_fill_the_background_too() {
    type Edit = fn(&mut Document, LayerId);
    let cases: [(&str, Edit); 13] = [
        ("opacity", |doc, id| doc.layer_mut(id).unwrap().opacity = 0.5),
        ("clipped to a smaller raster", |doc, id| {
            let fmt = doc.pixel_format();
            let mut base = Layer::raster("Base", fmt);
            base.surface_mut().unwrap().fill_rect(Rect::new(30, 20, 50, 40), &from_rgba(&fmt, TEAL));
            let at = doc.layers.iter().position(|l| l.id == id).unwrap();
            doc.layers.insert(at, base);
            doc.layer_mut(id).unwrap().clipped = true;
        }),
        ("blend if", |doc, id| {
            let mut range = photocraft_doc::BlendRange::FULL;
            range.black = [20, 20];
            doc.layer_mut(id).unwrap().blend_if.ranges = vec![[range, photocraft_doc::BlendRange::FULL]];
        }),
        ("excluded channels", |doc, id| doc.layer_mut(id).unwrap().excluded_channels = 1),
        ("fill opacity", |doc, id| doc.layer_mut(id).unwrap().fill_opacity = 0.5),
        ("multiply", |doc, id| doc.layer_mut(id).unwrap().blend = photocraft_doc::BlendMode::Multiply),
        ("mask", |doc, id| doc.layer_mut(id).unwrap().mask = Some(photocraft_doc::LayerMask::hide_all())),
        ("translucent group", |doc, id| group_around(doc, id, |group| group.opacity = 0.5)),
        ("vector mask", |doc, id| {
            doc.layer_mut(id).unwrap().vector_mask = Some(photocraft_doc::VectorMask::new(photocraft_doc::Path::default()));
        }),
        ("effects", |doc, id| {
            let common = photocraft_doc::effects::FxCommon::new(photocraft_doc::BlendMode::Normal, 1.0);
            let effect = photocraft_doc::Effect::ColorOverlay { common, color: photocraft_color::Color::rgb(0.0, 0.0, 0.0) };
            doc.layer_mut(id).unwrap().effects.items.push(effect);
        }),
        ("advanced blending", |doc, id| doc.layer_mut(id).unwrap().advanced.knockout = photocraft_doc::Knockout::Shallow),
        ("frame", |doc, id| {
            group_around(doc, id, |group| {
                use photocraft_doc::vector::{Path, Subpath};
                group.frame = Some(Box::new(photocraft_doc::Frame {
                    path: Path::new(vec![Subpath::polygon(&[(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)])]),
                    transform: photocraft_geom::Affine {
                        m: [f64::from(BLOCKS.width()), 0.0, 0.0, f64::from(BLOCKS.height()), f64::from(BLOCKS.x0), f64::from(BLOCKS.y0)],
                    },
                    stroke: None,
                }));
            });
        }),
        // A board smaller than the canvas clips the layer, so its fill doesn't show past the board.
        ("artboard", |doc, id| {
            group_around(doc, id, |group| {
                group.blend = photocraft_doc::BlendMode::Normal;
                if let photocraft_doc::LayerContent::Group(g) = &mut group.content {
                    g.artboard = Some(photocraft_doc::Artboard::new(BLOCKS));
                }
            });
        }),
    ];
    for (case, edit) in cases {
        for frame in [grown(), turned()] {
            let (mut s, bg, active) = blocks(edit);
            crop(&mut s, frame.clone(), true);
            let what = format!("{case}, {frame}");
            let area = if frame == grown() { STRIP } else { Rect::new(0, 0, 4, 4) };
            assert_eq!(magenta(&s, bg, area), 0, "{what}: the Background is synthesised");
            let surf = doc(&s).layer(active).unwrap().surface().unwrap();
            assert!(surf.rgba(area.x0 + 1, area.y0 + 1)[3] > 0.9, "{what}: the active layer is filled too");
            assert_eq!(step(&s), Some("Content-aware Crop"), "{what}");
        }
    }
}

/// The unmeasured look fills the Background too, so its own pixels hidden in the added area are the
/// fill's, not another layer's: the crop stays a synthesising one.
#[test]
fn hidden_background_pixels_do_not_stop_the_fill_of_a_translucent_active_layer() {
    let (mut s, bg, _) = blocks(|doc, id| {
        let fmt = doc.pixel_format();
        doc.background_mut().unwrap().surface_mut().unwrap().fill_rect(Rect::new(80, 0, 90, 60), &from_rgba(&fmt, TEAL));
        doc.layer_mut(id).unwrap().opacity = 0.5;
    });
    crop(&mut s, grown(), true);
    assert_eq!(step(&s), Some("Content-aware Crop"));
    assert_eq!(magenta(&s, bg, STRIP), 0);
}

/// The Background is a layer the fill doesn't go to, so its own pixels hidden in the added area make
/// a plain crop as any other layer's do (#17689); alone it is the target and is filled over them.
#[test]
fn hidden_background_pixels_in_the_added_area_make_a_plain_crop() {
    let hide = |doc: &mut Document| {
        let fmt = doc.pixel_format();
        doc.background_mut().unwrap().surface_mut().unwrap().fill_rect(Rect::new(80, 0, 90, 60), &from_rgba(&fmt, TEAL));
    };
    let (mut s, _, active) = blocks(|doc, _| hide(doc));
    crop(&mut s, grown(), true);
    assert_eq!(step(&s), Some("Crop"));
    assert_eq!(doc(&s).layer(active).unwrap().surface().unwrap().content_bounds(), BLOCKS, "nothing is synthesised");

    let (mut s, bg) = striped();
    s.edit("Hidden pixels", |doc, _| {
        hide(doc);
        Ok(())
    })
    .unwrap();
    crop(&mut s, grown(), true);
    assert_eq!(step(&s), Some("Content-aware Crop"));
    assert_eq!(magenta(&s, bg, STRIP), 0);
}

/// A layer whose default pixel is opaque shows it everywhere no tile differs, so it has pixels to
/// sample inside the frame even with no tile of its own: it takes the fill alone and the Background
/// keeps the background colour.
#[test]
fn an_active_layer_with_an_opaque_default_pixel_takes_the_fill_alone() {
    let (mut s, bg, _) = blocks(|doc, id| {
        let fmt = doc.pixel_format();
        *doc.layer_mut(id).unwrap().surface_mut().unwrap() = photocraft_raster::Surface::with_default(fmt, &from_rgba(&fmt, TEAL));
    });
    crop(&mut s, grown(), true);
    assert_eq!(step(&s), Some("Content-aware Crop"));
    assert_eq!(magenta(&s, bg, STRIP), (STRIP.width() * STRIP.height()) as usize);
}
