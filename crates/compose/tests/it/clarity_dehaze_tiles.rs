//! A Clarity and Dehaze layer reads the pixels around each pixel (#22746). Tiles, bands and a
//! render of part of the canvas must still give exactly what one render of the whole canvas
//! gives: a tile that only saw its own pixels would show seams along the tile grid.
use photocraft_color::{BlendMode, ColorMode, SampleType};
use photocraft_compose::{Buffer, forget_haze, render, render_bands, render_layer, render_tiled};
use photocraft_doc::{Adjustment, Document, Effect, Layer, LayerContent, LayerMask, Path, Subpath, VectorMask};
use photocraft_geom::{Rect, Size};

/// 50 px squares of a dark and a light colour, so edges run near every seam of the 256 px tile
/// grid; with `adj` as an adjustment layer above them when given.
fn checkered(depth: SampleType, adj: Option<Adjustment>) -> Document {
    let mut doc = Document::new("clarity", Size::new(600, 420), ColorMode::Rgb, depth);
    let mut layer = Layer::raster("photo", doc.pixel_format());
    let surface = layer.surface_mut().unwrap();
    for y in 0..9 {
        for x in 0..12 {
            let c: [f32; 4] = if (x + y) % 2 == 0 { [0.25, 0.3, 0.35, 1.0] } else { [0.75, 0.7, 0.6, 1.0] };
            surface.fill_rect(Rect::from_xywh(x * 50, y * 50, 50, 50), &c);
        }
    }
    doc.layers.push(layer);
    if let Some(adj) = adj {
        doc.layers.push(Layer::new("Clarity and Dehaze 1", LayerContent::Adjustment(adj)));
    }
    doc
}

fn max_diff(a: &Buffer, b: &Buffer) -> f32 {
    assert_eq!(a.rect, b.rect);
    a.px.iter().zip(&b.px).flat_map(|(p, q)| p.iter().zip(q).map(|(x, y)| (x - y).abs())).fold(0.0, f32::max)
}

/// The pixels of `whole` inside `r`.
fn part(whole: &Buffer, r: Rect) -> Buffer {
    let mut out = Buffer::transparent(r);
    let w = r.width() as i32;
    for y in r.y0..r.y1 {
        for x in r.x0..r.x1 {
            out.px[((y - r.y0) * w + x - r.x0) as usize] = whole.get(x, y);
        }
    }
    out
}

const SETTINGS: [(f32, f32); 3] = [(60.0, 0.0), (0.0, 50.0), (-40.0, 35.0)];

#[test]
fn tiles_bands_and_parts_agree_with_the_whole_canvas() {
    for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
        for (clarity, dehaze) in SETTINGS {
            let what = format!("{depth:?} clarity {clarity} dehaze {dehaze}");
            let doc = checkered(depth, Some(Adjustment::ClarityDehaze { clarity, dehaze }));
            let bounds = doc.bounds();
            // One tile larger than the canvas: every pixel sees all of its neighbours.
            let whole = render_tiled(&doc, bounds, 1024);
            assert_eq!(max_diff(&render(&doc, bounds), &whole), 0.0, "{what}: 256 px tiles");
            assert_eq!(max_diff(&render_tiled(&doc, bounds, 100), &whole), 0.0, "{what}: 100 px tiles");
            // Bands of one tile row each.
            let mut banded = Buffer::transparent(bounds);
            render_bands(&doc, bounds, 256, |band| -> Result<(), ()> {
                for y in band.rect.y0..band.rect.y1 {
                    for x in band.rect.x0..band.rect.x1 {
                        banded.px[(y * bounds.width() as i32 + x) as usize] = band.get(x, y);
                    }
                }
                Ok(())
            })
            .unwrap();
            assert_eq!(max_diff(&banded, &whole), 0.0, "{what}: bands");
            // A repaint of a damaged rectangle across a seam.
            let damage = Rect::new(230, 190, 290, 300);
            assert_eq!(max_diff(&render(&doc, damage), &part(&whole, damage)), 0.0, "{what}: a damaged rectangle");
        }
    }
}

#[test]
fn the_layer_changes_the_composite_only_when_set() {
    for depth in [SampleType::U8, SampleType::U16, SampleType::F32] {
        let plain = render(&checkered(depth, None), Rect::new(0, 0, 600, 420));
        let neutral = render(&checkered(depth, Some(Adjustment::ClarityDehaze { clarity: 0.0, dehaze: 0.0 })), Rect::new(0, 0, 600, 420));
        // Up to the rounding to the document's levels an adjustment layer's result gets.
        assert!(max_diff(&neutral, &plain) <= 1e-4, "{depth:?}: both at 0 change nothing");
        for (clarity, dehaze) in SETTINGS {
            let set = render(&checkered(depth, Some(Adjustment::ClarityDehaze { clarity, dehaze })), Rect::new(0, 0, 600, 420));
            assert!(max_diff(&set, &plain) > 0.02, "{depth:?} clarity {clarity} dehaze {dehaze} changed nothing");
        }
    }
}

#[test]
fn a_rect_past_the_canvas_agrees_with_itself_cut_into_tiles() {
    // Tiles that straddle or lie past the canvas edge still see their neighbours inside the rect.
    let doc = checkered(SampleType::U8, Some(Adjustment::ClarityDehaze { clarity: 60.0, dehaze: 30.0 }));
    // The second band starts at y = 432, inside the raster's rows past the canvas (420..450): a band
    // whose margin stopped at its own end would not see them.
    let rect = Rect::new(400, -80, 1100, 480);
    let whole = render_tiled(&doc, rect, 2048);
    assert_eq!(max_diff(&render_tiled(&doc, rect, 256), &whole), 0.0, "256 px tiles");
    assert_eq!(max_diff(&render_tiled(&doc, rect, 100), &whole), 0.0, "100 px tiles");
    // Bands of one tile row each: the margin of a band past the canvas runs on into the next band.
    let mut banded = Buffer::transparent(rect);
    render_bands(&doc, rect, 1, |band| -> Result<(), ()> {
        for y in band.rect.y0..band.rect.y1 {
            for x in band.rect.x0..band.rect.x1 {
                banded.px[((y - rect.y0) * rect.width() as i32 + x - rect.x0) as usize] = band.get(x, y);
            }
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(max_diff(&banded, &whole), 0.0, "bands");
}

#[test]
fn bands_past_the_canvas_see_the_rest_of_the_request() {
    // The raster runs on below the canvas; a band that ends there must still see the rows of the
    // next band, as one render of the whole request does.
    let mut doc = checkered(SampleType::U8, Some(Adjustment::ClarityDehaze { clarity: 60.0, dehaze: 30.0 }));
    let surface = doc.layers[0].surface_mut().unwrap();
    for y in 9..16 {
        for x in 0..12 {
            let c: [f32; 4] = if (x + y) % 2 == 0 { [0.25, 0.3, 0.35, 1.0] } else { [0.75, 0.7, 0.6, 1.0] };
            surface.fill_rect(Rect::from_xywh(x * 50, y * 50, 50, 50), &c);
        }
    }
    let rect = Rect::new(0, -60, 600, 800);
    let whole = render_tiled(&doc, rect, 2048);
    let mut banded = Buffer::transparent(rect);
    let w = rect.width() as i32;
    render_bands(&doc, rect, 256, |band| -> Result<(), ()> {
        for y in band.rect.y0..band.rect.y1 {
            for x in band.rect.x0..band.rect.x1 {
                banded.px[((y - rect.y0) * w + x - rect.x0) as usize] = band.get(x, y);
            }
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(max_diff(&banded, &whole), 0.0, "bands past the canvas");
}

#[test]
fn a_part_far_from_the_brightest_area_still_dehazes_against_it() {
    // Dehaze's haze colour is the brightest of the whole canvas: a white corner sets it for a
    // repaint of the far corner too, which holds only the two squares' colours.
    let mut doc = checkered(SampleType::U8, Some(Adjustment::ClarityDehaze { clarity: 0.0, dehaze: 60.0 }));
    doc.layers[0].surface_mut().unwrap().fill_rect(Rect::from_xywh(0, 0, 20, 20), &[1.0; 4]);
    let whole = render_tiled(&doc, doc.bounds(), 1024);
    let far = Rect::new(400, 300, 600, 420);
    assert_eq!(max_diff(&render(&doc, far), &part(&whole, far)), 0.0, "a far part");
    // Without the white corner the light squares are the haze colour, and the far part differs.
    let plain = checkered(SampleType::U8, Some(Adjustment::ClarityDehaze { clarity: 0.0, dehaze: 60.0 }));
    assert!(max_diff(&render(&plain, far), &part(&whole, far)) > 0.02, "the white corner counts");
}

#[test]
fn a_canvas_too_large_to_composite_at_once_dehazes_against_its_brightest_area() {
    // Past the limit the haze colour is found on a reduced copy: 17 MP here, white over the left end.
    let far = Rect::new(18900, 800, 18964, 864);
    let dehazed = |white: bool| {
        let mut doc = Document::new("large", Size::new(19000, 900), ColorMode::Rgb, SampleType::U8);
        let mut layer = Layer::raster("photo", doc.pixel_format());
        let surface = layer.surface_mut().unwrap();
        surface.fill_rect(Rect::new(0, 0, 19000, 900), &[0.5, 0.5, 0.5, 1.0]);
        if white {
            surface.fill_rect(Rect::new(0, 0, 300, 900), &[1.0; 4]);
        }
        doc.layers.push(layer);
        let before = render(&doc, far);
        doc.layers.push(Layer::new("Dehaze", LayerContent::Adjustment(Adjustment::ClarityDehaze { clarity: 0.0, dehaze: 60.0 })));
        max_diff(&render(&doc, far), &before)
    };
    assert!(dehazed(true) > 0.02, "the far grey is hazier than the white area and deepens");
    assert!(dehazed(false) < 1e-2, "without it the grey is the haze colour itself and stays");
}

fn dehaze_layer() -> Layer {
    Layer::new("Dehaze", LayerContent::Adjustment(Adjustment::ClarityDehaze { clarity: 0.0, dehaze: 60.0 }))
}

#[test]
fn a_group_whose_mask_hides_its_effects_does_not_seam() {
    // The compositor draws a copy of such a group, whose Dehaze layer must still find its colour.
    let mut doc = checkered(SampleType::U8, None);
    let mut photo = doc.layers.pop().unwrap();
    photo.surface_mut().unwrap().fill_rect(Rect::from_xywh(0, 0, 20, 20), &[1.0; 4]);
    let mut group = Layer::group("styled", vec![photo, dehaze_layer()]);
    group.effects.items.push(Effect::default_drop_shadow());
    group.mask = Some(LayerMask::reveal_all());
    group.advanced.layer_mask_hides_effects = true;
    doc.layers.push(group);
    let whole = render_tiled(&doc, doc.bounds(), 1024);
    assert!(max_diff(&render_tiled(&doc, doc.bounds(), 100), &whole) <= 1e-4, "100 px tiles");
}

#[test]
fn a_layer_clipped_to_the_group_renews_its_haze_colour() {
    // With a layer clipped to it the group renders isolated: its Dehaze layer no longer sees the white below.
    let mut doc = Document::new("clipped", Size::new(64, 64), ColorMode::Rgb, SampleType::U8);
    let filled = |name: &str, rect: Rect, v: f32| {
        let mut l = Layer::raster(name, doc.pixel_format());
        l.surface_mut().unwrap().fill_rect(rect, &[v, v, v, 1.0]);
        l
    };
    let (white, grey) = (filled("white", Rect::new(0, 0, 64, 64), 1.0), filled("grey", Rect::new(0, 0, 32, 64), 0.5));
    let mut above = Layer::raster("clipped", doc.pixel_format());
    above.clipped = true;
    doc.layers.push(white);
    doc.layers.push(Layer::group("group", vec![grey, dehaze_layer()]));
    let open = render(&doc, doc.bounds());
    doc.layers.push(above);
    let isolated = render(&doc, doc.bounds());
    forget_haze(doc.id);
    assert_eq!(max_diff(&isolated, &render(&doc, doc.bounds())), 0.0, "the remembered colour is the one found afresh");
    assert!(max_diff(&isolated, &open) > 0.02, "the clipped layer isolates the group");
}

#[test]
fn a_mask_the_reduced_copy_drops_still_gets_the_shared_haze_colour() {
    // The reduced copy samples even columns; the mask shows odd ones only.
    let far = Rect::new(18900, 800, 18964, 864);
    let mut doc = Document::new("large", Size::new(19000, 900), ColorMode::Rgb, SampleType::U8);
    let mut photo = Layer::raster("photo", doc.pixel_format());
    let surface = photo.surface_mut().unwrap();
    surface.fill_rect(Rect::new(0, 0, 19000, 900), &[0.5, 0.5, 0.5, 1.0]);
    surface.fill_rect(Rect::new(0, 0, 300, 900), &[1.0; 4]);
    doc.layers.push(photo);
    let before = render(&doc, far);
    let mut dehaze = dehaze_layer();
    let mut mask = LayerMask::hide_all();
    for x in (far.x0 + 1..far.x1).step_by(2) {
        mask.surface.fill_rect(Rect::new(x, far.y0, x + 1, far.y1), &[1.0]);
    }
    dehaze.mask = Some(mask);
    doc.layers.push(dehaze);
    assert!(max_diff(&render(&doc, far), &before) > 0.02, "the grey deepens against the white at the other end");
}

#[test]
fn a_group_rendered_alone_dehazes_its_encoded_samples_like_the_document() {
    // Commands that read one layer's colours render it without the document's depth.
    let mut doc = checkered(SampleType::U8, None);
    let photo = doc.layers.pop().unwrap();
    doc.layers.push(Layer::group("group", vec![photo, dehaze_layer()]));
    let alone = render_layer(&doc.layers[0], doc.bounds());
    assert!(max_diff(&alone, &render(&doc, doc.bounds())) < 0.01, "up to the rounding to 8-bit levels");
}

#[test]
fn a_nested_group_drawn_twice_finds_a_haze_colour_for_each_input() {
    // A layer clipped to a pass-through group is applied to the group drawn alone, where the grey
    // is the brightest colour and stays; over the white below, the same Dehaze layer deepens it.
    let mut doc = Document::new("nested", Size::new(64, 64), ColorMode::Rgb, SampleType::U8);
    let filled = |name: &str, v: f32| {
        let mut l = Layer::raster(name, doc.pixel_format());
        l.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 32, 64), &[v, v, v, 1.0]);
        l
    };
    let (grey, mut shade) = (filled("grey", 0.5), filled("shade", 0.5));
    let mut white = filled("white", 1.0);
    white.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 64, 64), &[1.0; 4]);
    shade.clipped = true;
    shade.blend = BlendMode::Multiply;
    doc.layers.push(white);
    doc.layers.push(Layer::group("outer", vec![Layer::group("inner", vec![grey, dehaze_layer()])]));
    let open = render(&doc, doc.bounds()).get(8, 8)[0];
    assert!(open < 0.4, "deepened against the white: {open}");
    doc.layers.push(shade);
    // Multiply takes half of the group drawn alone, 0.5, away.
    let shaded = render(&doc, doc.bounds()).get(8, 8)[0];
    assert!((shaded - (open - 0.25)).abs() < 0.01, "{shaded}, from {open}");
}

#[test]
fn pixels_outside_the_canvas_do_not_set_the_haze_colour() {
    let mut doc = Document::new("moved", Size::new(64, 64), ColorMode::Rgb, SampleType::U8);
    let mut photo = Layer::raster("photo", doc.pixel_format());
    let surface = photo.surface_mut().unwrap();
    surface.fill_rect(Rect::new(0, 0, 64, 64), &[0.5, 0.5, 0.5, 1.0]);
    surface.fill_rect(Rect::new(0, 0, 32, 32), &[0.3, 0.3, 0.3, 1.0]);
    surface.fill_rect(Rect::new(70, 0, 90, 64), &[1.0; 4]);
    doc.layers.push(photo);
    doc.layers.push(dehaze_layer());
    let past = render(&doc, Rect::new(0, 0, 100, 64));
    assert_eq!(max_diff(&part(&past, doc.bounds()), &render(&doc, doc.bounds())), 0.0);
}

#[test]
fn a_vector_masked_bright_layer_counts_on_a_canvas_too_large_to_composite_at_once() {
    // Its mask lies past the right end of the reduced copy unless it is scaled with it.
    let mut doc = Document::new("large", Size::new(19000, 900), ColorMode::Rgb, SampleType::U8);
    let filled = |v: f32| {
        let mut l = Layer::raster("fill", doc.pixel_format());
        l.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 19000, 900), &[v, v, v, 1.0]);
        l
    };
    let (grey, mut white) = (filled(0.5), filled(1.0));
    white.vector_mask = Some(VectorMask::new(Path::new(vec![Subpath::polygon(&[(15000.0, 0.0), (19000.0, 0.0), (19000.0, 900.0), (15000.0, 900.0)])])));
    doc.layers.push(grey);
    doc.layers.push(white);
    let near = Rect::new(0, 0, 64, 64);
    let before = render(&doc, near);
    doc.layers.push(dehaze_layer());
    assert!(max_diff(&render(&doc, near), &before) > 0.02, "the grey deepens against the white");
}

#[test]
fn a_flat_32_bit_highlight_keeps_its_value_under_clarity() {
    for (v, clarity) in [16384.0, 1e9].into_iter().flat_map(|v| [(v, 100.0), (v, -100.0)]) {
        let mut doc = Document::new("bright", Size::new(64, 64), ColorMode::Rgb, SampleType::F32);
        let mut l = Layer::raster("light", doc.pixel_format());
        l.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 64, 64), &[v, v, v, 1.0]);
        doc.layers.push(l);
        let before = render(&doc, doc.bounds()).get(32, 32)[0];
        doc.layers.push(Layer::new("Clarity", LayerContent::Adjustment(Adjustment::ClarityDehaze { clarity, dehaze: 0.0 })));
        let after = render(&doc, doc.bounds()).get(32, 32)[0];
        assert!((after / before - 1.0).abs() < 1e-3, "Clarity {clarity}: {before} became {after}");
    }
}
