//! #30947: with a selection, Content-Aware Scale scales only the selected pixels and leaves the rest of the layer
//! where it was.

use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

const SCALE: &str = "edit.contentAwareScale";
const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
const CLEAR: [f32; 4] = [0.0, 0.0, 0.0, 0.0];

/// The issue's document: 200 x 100 px, RGB, 8 bit, white Background; layer "L" (active) with a red square
/// 20,20-80,80 and a blue one 120,20-180,80.
fn session() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "L"})).unwrap();
    let layer = s.active().unwrap().active_layer.unwrap();
    s.edit("paint", |doc, _| {
        let surface = doc.layer_mut(layer).unwrap().surface_mut().unwrap();
        surface.fill_rect(Rect::new(20, 20, 80, 80), &RED);
        surface.fill_rect(Rect::new(120, 20, 180, 80), &BLUE);
        Ok(())
    })
    .unwrap();
    (s, layer)
}

fn rgba(s: &Session, id: LayerId, x: i32, y: i32) -> [f32; 4] {
    s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().rgba(x, y)
}

fn assert_near(got: [f32; 4], want: [f32; 4], what: &str) {
    assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() <= 1.5 / 255.0), "{what}: {got:?}, want {want:?}");
}

fn ellipse(s: &mut Session) {
    s.execute("select.rect", json!({"x": 20, "y": 20, "width": 60, "height": 60, "ellipse": true})).unwrap();
}

#[test]
fn pixels_outside_an_elliptical_selection_keep_their_place_and_colour() {
    let (mut s, id) = session();
    ellipse(&mut s);
    s.execute(SCALE, json!({"scaleX": 50, "x": 35})).unwrap();
    // The ellipse's corners: outside the selection, so still red, also outside the scaled box (35-65).
    for (x, y) in [(21, 21), (78, 21), (21, 78), (78, 78), (75, 23)] {
        assert_near(rgba(&s, id, x, y), RED, &format!("corner pixel {x},{y}"));
    }
    // The selected pixels left of and right of the scaled piece are gone.
    for (x, y) in [(25, 50), (75, 50)] {
        assert_near(rgba(&s, id, x, y), CLEAR, &format!("vacated pixel {x},{y}"));
    }
    // The scaled piece, and the blue square that wasn't selected.
    assert_near(rgba(&s, id, 50, 50), RED, "the scaled piece");
    assert_near(rgba(&s, id, 150, 50), BLUE, "the blue square");
}

#[test]
fn transparent_parts_of_the_piece_do_not_erase_unselected_pixels_under_the_box() {
    let (mut s, id) = session();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap();
    s.execute(SCALE, json!({"x": 60})).unwrap();
    // The piece covers 60-160; its transparent right part lies over the blue square's 120-160.
    for x in [141, 150, 159, 170] {
        assert_near(rgba(&s, id, x, 50), BLUE, &format!("blue at x {x}"));
    }
    // The red square moved with the piece to 80-140; where the blue one is under it, the piece's red wins.
    assert_near(rgba(&s, id, 100, 50), RED, "red moved");
    assert_near(rgba(&s, id, 130, 50), RED, "red over blue");
    assert_near(rgba(&s, id, 30, 50), CLEAR, "the selection vacated");
}

/// A rectangle clear of other pixels: the result is today's, the area vacated and the carved piece written at its
/// place. Pins behaviour that doesn't change.
#[test]
fn a_rectangular_selection_clear_of_other_pixels_gives_todays_result() {
    let (mut s, id) = session();
    let region = Rect::new(10, 10, 90, 90);
    let before = s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().read_region(region);
    let carved = photocraft_algo::seam::carve(80, 80, 4, &before, None, 40, 80);
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 80, "height": 80})).unwrap();
    s.execute(SCALE, json!({"scaleX": 50})).unwrap();
    let surface = s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().clone();
    let got = surface.read_region(Rect::new(10, 10, 50, 90));
    let worst = got.iter().zip(&carved).map(|(g, c)| (g - c).abs()).fold(0.0f32, f32::max);
    assert!(worst <= 1.0 / 255.0 + 1e-6, "the carved piece, largest difference {worst}");
    assert_near(surface.rgba(70, 50), CLEAR, "the rest of the area vacated");
    for x in [120, 150, 179] {
        assert_near(surface.rgba(x, 50), BLUE, &format!("blue at x {x}"));
    }
}

/// On the Background, which has no transparency, the unselected corners keep their colour too.
#[test]
fn the_background_keeps_its_unselected_pixels() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("paint", |doc, _| {
        doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(Rect::new(20, 20, 80, 80), &RED);
        Ok(())
    })
    .unwrap();
    ellipse(&mut s);
    s.execute(SCALE, json!({"scaleX": 50, "x": 35})).unwrap();
    for (x, y) in [(21, 21), (78, 78), (75, 23)] {
        assert_near(rgba(&s, id, x, y), RED, &format!("corner pixel {x},{y}"));
    }
    // Vacated pixels take the background colour (white by default).
    assert_near(rgba(&s, id, 75, 50), WHITE, "vacated pixel");
    assert_near(rgba(&s, id, 50, 50), RED, "the scaled piece");
}

/// The live preview carves the same piece: outside the ellipse it is transparent.
#[test]
fn the_preview_scales_only_the_selected_pixels() {
    let (mut s, _) = session();
    ellipse(&mut s);
    let preview = super::ContentAwareScalePreview::new(&s, &json!({"scaleX": 50, "x": 35}), 4096).unwrap();
    assert_eq!(preview.size(), [30, 60]);
    let piece = preview.run(&crate::jobs::JobCtx::new()).unwrap();
    assert!(piece.format().alpha, "the piece has transparency");
    for (x, y) in [(0, 0), (29, 0), (0, 59), (29, 59)] {
        assert!(piece.rgba(x, y)[3] < 0.1, "piece corner {x},{y} is outside the selection: {:?}", piece.rgba(x, y));
    }
    assert_near(piece.rgba(15, 30), RED, "the piece's middle");
}

/// What the box shows before it is scaled and the area under it match the commit: only the selected pixels are
/// lifted and vacated.
#[test]
fn the_box_starts_from_the_selected_pixels_and_vacates_only_them() {
    let (mut s, id) = session();
    ellipse(&mut s);
    let region = Rect::new(20, 20, 80, 80);
    let doc = s.active().unwrap().doc.clone();
    let source = super::content_aware_scale_source(&doc, id, region).unwrap().unwrap();
    assert!(source.rgba(21, 21)[3] < 0.1, "a corner outside the ellipse isn't lifted: {:?}", source.rgba(21, 21));
    assert_near(source.rgba(50, 50), RED, "the selected pixels are lifted");
    let mut vacated = (*doc).clone();
    super::content_aware_scale_vacate(&mut vacated, id, region, WHITE).unwrap();
    let surface = vacated.layer(id).unwrap().surface().unwrap();
    assert_near(surface.rgba(21, 21), RED, "the corner stays");
    assert_near(surface.rgba(50, 50), CLEAR, "the selected pixels are vacated");
    // No selection: no lifted source, and the layer's content box is vacated as before.
    s.execute("select.deselect", json!({})).unwrap();
    assert!(super::content_aware_scale_source(&s.active().unwrap().doc, id, region).unwrap().is_none());
}

/// A selection of half coverage over the red square: a scale that leaves the area's size and place as they are
/// leaves its pixels as they are, where splitting them by coverage and putting the piece back over the rest would
/// leave alpha 0.75.
#[test]
fn an_unchanged_box_leaves_soft_selected_pixels_as_they_are() {
    let (mut s, id) = session();
    let region = Rect::new(20, 20, 80, 80);
    let before = s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().read_region(region);
    s.edit("soft selection", |doc, _| {
        let mut sel = photocraft_raster::Surface::new(photocraft_color::PixelFormat::GRAY8);
        sel.fill_rect(region, &[0.5]);
        doc.selection = Some(sel);
        Ok(())
    })
    .unwrap();
    s.execute(SCALE, json!({"scaleX": 100})).unwrap();
    let after = s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().read_region(region);
    let worst = after.iter().zip(&before).map(|(a, b)| (a - b).abs()).fold(0.0f32, f32::max);
    assert!(worst <= 1.0 / 255.0 + 1e-6, "largest difference {worst}: {:?}", rgba(&s, id, 50, 50));
}

/// Red, blue, red in a row with only the reds selected: the colour of the unselected blue pixel doesn't bleed into the
/// scaled piece, neither by resampling (Amount 0, 3 to 2 px) nor by inserted seams (Amount 100, 3 to 5 px).
#[test]
fn unselected_colours_do_not_bleed_into_the_scaled_piece() {
    let session = || {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 1, "background": "white"})).unwrap();
        s.execute("layer.new.layer", json!({"name": "L"})).unwrap();
        let id = s.active().unwrap().active_layer.unwrap();
        s.edit("paint", |doc, _| {
            let surface = doc.layer_mut(id).unwrap().surface_mut().unwrap();
            surface.fill_rect(Rect::new(0, 0, 3, 1), &RED);
            surface.fill_rect(Rect::new(1, 0, 2, 1), &BLUE);
            let mut sel = photocraft_raster::Surface::new(photocraft_color::PixelFormat::GRAY8);
            sel.fill_rect(Rect::new(0, 0, 1, 1), &[1.0]);
            sel.fill_rect(Rect::new(2, 0, 3, 1), &[1.0]);
            doc.selection = Some(sel);
            Ok(())
        })
        .unwrap();
        (s, id)
    };
    let red_only = |px: [f32; 4], what: &str| {
        assert!(px[3] <= 0.01 || (px[0] >= 0.98 && px[2] <= 0.02), "{what}: {px:?} shows the unselected blue");
    };
    for (width, amount) in [(2, 0), (5, 100)] {
        let (s, _) = session();
        let preview = super::ContentAwareScalePreview::new(&s, &json!({"width": width, "amount": amount}), 4096).unwrap();
        let piece = preview.run(&crate::jobs::JobCtx::new()).unwrap();
        for x in 0..width {
            red_only(piece.rgba(x, 0), &format!("preview, {width} px at Amount {amount}, x {x}"));
        }
    }
    // The command: the first pixel lies over a vacated one, so it shows the piece alone.
    let (mut s, id) = session();
    s.execute(SCALE, json!({"width": 2, "amount": 0})).unwrap();
    red_only(rgba(&s, id, 0, 0), "the command at x 0");
}

/// The box's source is lifted in bands of rows; across their seams it is the selected pixels as one lift gives them.
#[test]
fn the_box_source_is_the_same_across_its_bands() {
    let (mut s, id) = session();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 200, "height": 100, "ellipse": true})).unwrap();
    let region = Rect::new(0, 0, 200, 100);
    let doc = s.active().unwrap().doc.clone();
    let source = super::content_aware_scale_source(&doc, id, region).unwrap().unwrap();
    let surface = doc.layer(id).unwrap().surface().unwrap();
    let (whole, _) = super::lift(&surface.read_region(region), surface.format(), &doc.selection.as_ref().unwrap().read_region(region));
    let got = source.read_region(region);
    let worst = got.iter().zip(&whole).map(|(g, w)| (g - w).abs()).fold(0.0f32, f32::max);
    assert!(worst <= 1.0 / 255.0 + 1e-6, "largest difference {worst}");
}

/// A 32-bit layer keeps colour values above 1 through the selected scale, as it does without a selection.
#[test]
fn a_32_bit_selection_keeps_colours_above_one() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 20, "depth": 32, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "L"})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("bright", |doc, _| {
        doc.layer_mut(id).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 40, 20), &[2.0, 0.5, 0.25, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 40, "height": 20})).unwrap();
    s.execute(SCALE, json!({"width": 20, "amount": 0})).unwrap();
    let px = rgba(&s, id, 10, 10);
    assert!((px[0] - 2.0).abs() < 1e-3 && (px[3] - 1.0).abs() < 1e-3, "{px:?}");
}

/// Skin protection reads the selected pixels' own colours, not their colours times alpha: a translucent skin colour
/// beside a translucent gray keeps all its columns when the seams take half the width, in the command and in the preview.
#[test]
fn translucent_skin_is_protected_in_a_selection() {
    const SKIN: [f32; 4] = [0.8, 0.5, 0.3, 0.25];
    let session = || {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 20, "height": 4, "background": "white"})).unwrap();
        s.execute("layer.new.layer", json!({"name": "L"})).unwrap();
        let id = s.active().unwrap().active_layer.unwrap();
        s.edit("paint", |doc, _| {
            let surface = doc.layer_mut(id).unwrap().surface_mut().unwrap();
            surface.fill_rect(Rect::new(0, 0, 10, 4), &SKIN);
            surface.fill_rect(Rect::new(10, 0, 20, 4), &[0.5, 0.5, 0.5, 0.25]);
            Ok(())
        })
        .unwrap();
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 20, "height": 4})).unwrap();
        (s, id)
    };
    let skin = |px: [f32; 4], what: &str| assert!((px[0] - SKIN[0]).abs() < 0.02 && (px[2] - SKIN[2]).abs() < 0.02, "{what}: {px:?}");
    let p = json!({"width": 10, "amount": 100, "protectSkinTones": true});
    let (mut s, id) = session();
    s.execute(SCALE, p.clone()).unwrap();
    for x in 0..10 {
        skin(rgba(&s, id, x, 1), &format!("the command at x {x}"));
    }
    let (s, _) = session();
    let preview = super::ContentAwareScalePreview::new(&s, &p, 4096).unwrap();
    let piece = preview.run(&crate::jobs::JobCtx::new()).unwrap();
    for x in 0..10 {
        skin(piece.rgba(x, 1), &format!("the preview at x {x}"));
    }
}

/// Unselected pixels are not protected by their colour: skin-coloured pixels between two selected ones give their
/// place to the seams, and the selected pixels stay (in the box's preview, which shares the computation).
#[test]
fn unselected_skin_colours_do_not_take_the_place_of_selected_pixels() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 1, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "L"})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("paint", |doc, _| {
        let surface = doc.layer_mut(id).unwrap().surface_mut().unwrap();
        surface.fill_rect(Rect::new(0, 0, 6, 1), &[0.9, 0.7, 0.55, 1.0]);
        surface.fill_rect(Rect::new(0, 0, 1, 1), &[0.5, 0.5, 0.5, 1.0]);
        surface.fill_rect(Rect::new(5, 0, 6, 1), &[0.5, 0.5, 0.5, 1.0]);
        let mut sel = photocraft_raster::Surface::new(photocraft_color::PixelFormat::GRAY8);
        sel.fill_rect(Rect::new(0, 0, 1, 1), &[1.0]);
        sel.fill_rect(Rect::new(5, 0, 6, 1), &[1.0]);
        doc.selection = Some(sel);
        Ok(())
    })
    .unwrap();
    let p = json!({"width": 4, "amount": 100, "protectSkinTones": true});
    let preview = super::ContentAwareScalePreview::new(&s, &p, 4096).unwrap();
    let piece = preview.run(&crate::jobs::JobCtx::new()).unwrap();
    assert!(piece.rgba(0, 0)[3] > 0.5 && piece.rgba(3, 0)[3] > 0.5, "the selected end pixels stay: {:?} {:?}", piece.rgba(0, 0), piece.rgba(3, 0));
}

/// A Protect channel that is white over the unselected pixels between two selected ones does not keep them in place
/// at the selected pixels' cost: the protection counts only where the piece has pixels.
#[test]
fn a_protect_channel_over_unselected_pixels_does_not_take_the_place_of_selected_pixels() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 1, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "L"})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("paint", |doc, _| {
        let surface = doc.layer_mut(id).unwrap().surface_mut().unwrap();
        surface.fill_rect(Rect::new(0, 0, 6, 1), &[0.2, 0.4, 0.9, 1.0]);
        surface.fill_rect(Rect::new(0, 0, 1, 1), &[0.5, 0.5, 0.5, 1.0]);
        surface.fill_rect(Rect::new(5, 0, 6, 1), &[0.5, 0.5, 0.5, 1.0]);
        let mut sel = photocraft_raster::Surface::new(photocraft_color::PixelFormat::GRAY8);
        sel.fill_rect(Rect::new(0, 0, 1, 1), &[1.0]);
        sel.fill_rect(Rect::new(5, 0, 6, 1), &[1.0]);
        doc.selection = Some(sel);
        Ok(())
    })
    .unwrap();
    s.execute("channel.new", json!({"name": "Keep", "fill": "black"})).unwrap();
    s.edit("paint", |doc, _| {
        doc.channels[0].surface.fill_rect(Rect::new(1, 0, 5, 1), &[1.0]);
        Ok(())
    })
    .unwrap();
    let p = json!({"width": 4, "amount": 100, "protect": "Keep"});
    let preview = super::ContentAwareScalePreview::new(&s, &p, 4096).unwrap();
    let piece = preview.run(&crate::jobs::JobCtx::new()).unwrap();
    assert!(piece.rgba(0, 0)[3] > 0.5 && piece.rgba(3, 0)[3] > 0.5, "the selected end pixels stay: {:?} {:?}", piece.rgba(0, 0), piece.rgba(3, 0));
}
