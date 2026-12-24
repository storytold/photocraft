//! Layer Mask › Apply, From Transparency and Remove Black / White Matte edit a layer a band at a
//! time: every pixel as before, wherever the layer lies, and a refused buffer is a message.

use super::*;

const COMMANDS: [&str; 4] = ["layer.layerMask.apply", "layer.layerMask.fromTransparency", "layer.matting.removeBlackMatte", "layer.matting.removeWhiteMatte"];

/// Off the canvas ([`CANVAS`]) on every side and over several rows of tiles, none of its edges on a tile's.
const AREA: Rect = Rect { x0: -37, y0: -301, x1: 95, y1: 611 };
const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 60, y1: 600 };

/// A layer over [`AREA`] of soft-edged stripes, with clear rows wide enough to hold a whole band.
fn session(mode: &str, depth: u64, masked: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 60, "height": 600, "depth": depth, "mode": mode, "background": "transparent"})).unwrap();
    s.edit("setup", |doc, active| {
        let sample = doc.depth;
        let layer = doc.layer_mut(active.unwrap()).unwrap();
        let surf = layer.surface_mut().unwrap();
        let fmt = surf.format();
        let (mut px, mut cover) = (Vec::new(), Vec::new());
        for y in AREA.y0..AREA.y1 {
            for x in AREA.x0..AREA.x1 {
                let clear = (-10..270).contains(&y);
                let a = if clear { 0.0 } else { (x + 2 * y).rem_euclid(5) as f32 / 4.0 };
                px.extend(photocraft_raster::from_rgba(&fmt, [0.8 * a, 0.4 * a, 0.2 * a, a]));
                cover.push((3 * x + y).rem_euclid(7) as f32 / 6.0);
            }
        }
        surf.write_region(AREA, &px);
        surf.prune();
        if masked {
            let mut mask = crate::commands::mask_at_depth(LayerMask::hide_all(), sample)?;
            mask.surface.write_region(AREA, &cover);
            layer.mask = Some(mask);
        }
        Ok(())
    })
    .unwrap();
    s
}

fn layer(s: &Session) -> &Layer {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap()
}

#[test]
fn every_pixel_of_a_layer_past_the_canvas_is_edited_once() {
    for depth in [8, 16, 32] {
        for id in COMMANDS {
            let mut s = session("rgb", depth, id == COMMANDS[0]);
            let before = layer(&s).clone();
            s.execute(id, json!({})).unwrap();
            let after = layer(&s);
            let (old, new) = (before.surface().unwrap(), after.surface().unwrap());
            // Two roundings to the layer's depth.
            let close = |a: f32, b: f32| (a - b).abs() <= if depth == 8 { 0.0045 } else { 0.0001 };
            for y in AREA.y0..AREA.y1 {
                for x in AREA.x0..AREA.x1 {
                    let (o, n) = (old.rgba(x, y), new.rgba(x, y));
                    let at = format!("{id} at {depth} bits, ({x}, {y}): {o:?} -> {n:?}");
                    match id {
                        "layer.layerMask.apply" => assert!(close(n[3], o[3] * before.mask.as_ref().unwrap().value(x, y)), "{at}"),
                        "layer.layerMask.fromTransparency" => {
                            assert!(n[3] == 1.0 && close(after.mask.as_ref().unwrap().value(x, y), o[3]), "{at}");
                        }
                        // Matting works on the canvas only.
                        _ if !CANVAS.contains(x, y) => assert_eq!(n, o, "{at}"),
                        _ => {
                            assert_eq!(n[3], o[3], "{at}");
                            let white = if id.contains("White") { 1.0 } else { 0.0 };
                            // Laid back over the matte, the colour is the one the layer had.
                            if o[3] > 0.0 && o[3] < 1.0 && n[..3].iter().all(|v| *v > 0.0 && *v < 1.0) {
                                for c in 0..3 {
                                    assert!(close(n[c] * o[3] + white * (1.0 - o[3]), o[c]), "{at}");
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// What `id` makes of `before`, worked out over the whole layer in one piece: its pixels, and the
/// mask From Transparency gives it.
fn in_one_piece(id: &str, before: &Layer) -> (Surface, Option<Vec<f32>>) {
    let mut surf = before.surface().unwrap().clone();
    let matte = id.contains("matting");
    let r = if matte { surf.content_bounds().intersect(&CANVAS) } else { surf.content_bounds() };
    let mut px = read_rgba(&surf, r);
    let mut alpha = None;
    match id {
        "layer.layerMask.apply" => {
            let mut cover = Vec::new();
            match photocraft_compose::masks::combined_mask(before, CANVAS.union(&r)) {
                Some(softened) => softened.read_region_into(r, &mut cover),
                None => before.mask.as_ref().unwrap().values_into(r, &mut cover),
            }
            px.iter_mut().zip(cover).for_each(|(q, k)| q[3] *= k);
        }
        "layer.layerMask.fromTransparency" => {
            alpha = Some(px.iter().map(|q| q[3]).collect());
            px.iter_mut().for_each(|q| q[3] = 1.0);
        }
        _ => {
            let white = if id.contains("White") { 1.0 } else { 0.0 };
            for q in px.iter_mut().filter(|q| q[3] > 0.0 && q[3] < 1.0) {
                let a = q[3];
                q[..3].iter_mut().for_each(|v| *v = ((*v - white * (1.0 - a)) / a).clamp(0.0, 1.0));
            }
        }
    }
    write_rgba(&mut surf, r, &px);
    (surf, alpha)
}

/// `feather` 0 or not, the mask at less than full density: a soft mask crosses the bands' edges.
fn is_the_one_piece_result(id: &str, mode: &str, depth: u64, feather: f32) {
    let mut s = session(mode, depth, id == COMMANDS[0]);
    if id == COMMANDS[0] {
        s.edit("mask", |doc, active| {
            let mask = doc.layer_mut(active.unwrap()).unwrap().mask.as_mut().unwrap();
            (mask.density, mask.feather) = (0.7, feather);
            Ok(())
        })
        .unwrap();
    }
    let before = layer(&s).clone();
    s.execute(id, json!({})).unwrap();
    let after = layer(&s);
    let (want, alpha) = in_one_piece(id, &before);
    let bits = |v: Vec<f32>| v.into_iter().map(f32::to_bits).collect::<Vec<_>>();
    let at = format!("{id}, {mode} at {depth} bits, feather {feather}");
    assert!(bits(after.surface().unwrap().read_region(AREA)) == bits(want.read_region(AREA)), "{at}");
    if let Some(alpha) = alpha {
        let r = before.surface().unwrap().content_bounds();
        let mut mask = crate::commands::mask_at_depth(LayerMask::hide_all(), s.active().unwrap().doc.depth).unwrap();
        mask.surface.write_region(r, &alpha);
        assert!(bits(after.mask.as_ref().unwrap().surface.read_region(AREA)) == bits(mask.surface.read_region(AREA)), "{at}: the mask");
    }
}

#[test]
fn bands_give_the_pixels_of_one_piece_in_every_mode() {
    for (mode, depths) in [("rgb", &[8, 16, 32][..]), ("grayscale", &[8, 16, 32]), ("cmyk", &[8, 16]), ("lab", &[8, 16])] {
        for &depth in depths {
            for id in COMMANDS {
                is_the_one_piece_result(id, mode, depth, 0.0);
            }
            is_the_one_piece_result(COMMANDS[0], mode, depth, 9.0);
        }
    }
}

/// From Transparency fills the whole area between two distant spots.
#[test]
fn from_transparency_over_a_huge_gap_is_refused() {
    let mut s = session("rgb", 8, false);
    s.edit("spot", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surf.fill_rect(Rect::from_xywh(100_000, 100_000, 4, 4), &[1.0; 4]);
        Ok(())
    })
    .unwrap();
    let before = s.active().unwrap().doc.clone();
    let why = s.execute("layer.layerMask.fromTransparency", json!({})).unwrap_err().to_string();
    assert!(why.contains("the document was not changed"), "{why}");
    assert!(std::sync::Arc::ptr_eq(&before, &s.active().unwrap().doc));
}

#[test]
fn a_refused_buffer_leaves_the_document_as_it_was() {
    for id in COMMANDS {
        let mut s = session("rgb", 8, id == COMMANDS[0]);
        let before = (s.active().unwrap().doc.clone(), s.active().unwrap().history.past_len());
        let mut refused = 0;
        loop {
            crate::allocation::fail_after_for_test(refused);
            let result = s.execute(id, json!({}));
            let Err(why) = result else { break };
            assert!(why.to_string().contains("not enough memory"), "{id}: {why}");
            let now = s.active().unwrap();
            assert!(std::sync::Arc::ptr_eq(&before.0, &now.doc) && before.1 == now.history.past_len(), "{id}: the document changed");
            refused += 1;
        }
        crate::allocation::fail_after_for_test(usize::MAX);
        // Refused in the first band and in later ones, after some of the layer was rewritten.
        assert!(refused > 2, "{id}: only {refused} buffers could be refused");
    }
}
