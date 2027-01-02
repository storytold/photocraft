//! #30919: an Amount between 0 and 100 % gives one image, not two half-transparent copies of every object.

use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

const SCALE: &str = "edit.contentAwareScale";
const SKY: [f32; 4] = [0.5, 0.7, 1.0, 1.0];
const GRASS: [f32; 4] = [0.2, 0.6, 0.2, 1.0];
const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const YELLOW: [f32; 4] = [1.0, 1.0, 0.0, 1.0];
const SKIN: [f32; 4] = [0.9, 0.7, 0.55, 1.0];
const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const COLOURS: [[f32; 4]; 6] = [SKY, GRASS, RED, YELLOW, SKIN, BLUE];
/// The area scaled (the layer's content) and where W 50 % placed at x 150 puts it.
const REGION: Rect = Rect { x0: 0, y0: 0, x1: 600, y1: 400 };
const DST: Rect = Rect { x0: 150, y0: 0, x1: 450, y1: 400 };

/// The issue's document: 600 x 400 px, RGB, 8 bit; a layer with sky (rows 0-200), grass (rows 200-400), a red square
/// 260,160-340,240, yellow squares 60,160-100,200 and 500,160-540,200, a skin-coloured one 140,260-200,320 and a
/// blue one 400,260-460,320.
fn session() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 600, "height": 400, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Scene"})).unwrap();
    let layer = s.active().unwrap().active_layer.unwrap();
    s.edit("paint", |doc, _| {
        let surface = doc.layer_mut(layer).unwrap().surface_mut().unwrap();
        for (rect, colour) in [
            (Rect::new(0, 0, 600, 200), SKY),
            (Rect::new(0, 200, 600, 400), GRASS),
            (Rect::new(260, 160, 340, 240), RED),
            (Rect::new(60, 160, 100, 200), YELLOW),
            (Rect::new(500, 160, 540, 200), YELLOW),
            (Rect::new(140, 260, 200, 320), SKIN),
            (Rect::new(400, 260, 460, 320), BLUE),
        ] {
            surface.fill_rect(rect, &colour);
        }
        Ok(())
    })
    .unwrap();
    (s, layer)
}

/// Which of the scene's colours `px` is, if any (within 8 levels of 255 per channel).
fn colour_of(px: [f32; 4]) -> Option<usize> {
    COLOURS.iter().position(|c| c.iter().zip(px).all(|(a, b)| (a - b).abs() <= 8.0 / 255.0))
}

/// The runs of a row: `(colour or None for a blend, length)`.
fn runs(row: &[[f32; 4]]) -> Vec<(Option<usize>, usize)> {
    let mut out: Vec<(Option<usize>, usize)> = Vec::new();
    for &px in row {
        let c = colour_of(px);
        match out.last_mut() {
            Some((last, n)) if *last == c => *n += 1,
            _ => out.push((c, 1)),
        }
    }
    out
}

/// Every blend in the row is an edge of at most 3 px, and each object shows once: `objects` gives how many runs of
/// each colour the row must have.
fn assert_one_image(row: &[[f32; 4]], objects: &[([f32; 4], usize)], what: &str) {
    let runs = runs(row);
    let longest_blend = runs.iter().filter(|(c, _)| c.is_none()).map(|(_, n)| *n).max().unwrap_or(0);
    assert!(longest_blend <= 3, "{what}: blended pixels only at edges, longest blend {longest_blend} px: {runs:?}");
    for &(colour, count) in objects {
        let index = COLOURS.iter().position(|c| *c == colour).unwrap();
        let found = runs.iter().filter(|(c, _)| *c == Some(index)).count();
        assert_eq!(found, count, "{what}: runs of colour {colour:?}: {runs:?}");
    }
}

fn row_of(s: &Session, id: LayerId, y: i32) -> Vec<[f32; 4]> {
    let surface = s.active().unwrap().doc.layer(id).unwrap().surface().unwrap();
    (DST.x0..DST.x1).map(|x| surface.rgba(x, y)).collect()
}

#[test]
fn amount_50_leaves_one_copy_of_each_object() {
    let (mut s, id) = session();
    s.execute(SCALE, json!({"scaleX": 50, "scaleY": 100, "amount": 50, "x": 150})).unwrap();
    assert_one_image(&row_of(&s, id, 180), &[(RED, 1), (YELLOW, 2)], "y 180");
    assert_one_image(&row_of(&s, id, 290), &[(SKIN, 1), (BLUE, 1)], "y 290");
}

/// The same at other Amounts, and for a height change: the column through the red square stays one sky, one red
/// square and one grass, with blends only at the edges.
#[test]
fn other_amounts_and_a_height_change_leave_one_copy_too() {
    for amount in [25, 75] {
        let (mut s, id) = session();
        s.execute(SCALE, json!({"scaleX": 50, "scaleY": 100, "amount": amount, "x": 150})).unwrap();
        assert_one_image(&row_of(&s, id, 180), &[(RED, 1), (YELLOW, 2)], &format!("amount {amount}, y 180"));
    }
    for amount in [25, 75] {
        let (mut s, id) = session();
        s.execute(SCALE, json!({"scaleX": 100, "scaleY": 50, "amount": amount})).unwrap();
        let surface = s.active().unwrap().doc.layer(id).unwrap().surface().unwrap();
        let column: Vec<[f32; 4]> = (0..200).map(|y| surface.rgba(300, y)).collect();
        assert_one_image(&column, &[(SKY, 1), (RED, 1), (GRASS, 1)], &format!("amount {amount}, column 300"));
    }
}

/// The live preview shares the computation: at full size it shows the same one image.
#[test]
fn the_preview_at_amount_50_shows_one_copy_too() {
    let (s, _) = session();
    let preview = super::ContentAwareScalePreview::new(&s, &json!({"scaleX": 50, "amount": 50, "x": 150}), 1024).unwrap();
    assert_eq!(preview.size(), [300, 400]);
    let piece = preview.run(&crate::jobs::JobCtx::new()).unwrap();
    let row = |y: i32| (0..300).map(|x| piece.rgba(x, y)).collect::<Vec<_>>();
    assert_one_image(&row(180), &[(RED, 1), (YELLOW, 2)], "preview y 180");
    assert_one_image(&row(290), &[(SKIN, 1), (BLUE, 1)], "preview y 290");
}

/// Amount 0 stays the plain resample and 100 the carving alone. Pins behaviour that doesn't change.
#[test]
fn amount_0_and_100_keep_todays_results() {
    use photocraft_algo::seam::{carve, resize_bilinear};
    let (s, id) = session();
    let img = s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().read_region(REGION);
    for (amount, want) in [(0, resize_bilinear(600, 400, 4, &img, 300, 400)), (100, carve(600, 400, 4, &img, None, 300, 400))] {
        let (mut s, id) = session();
        s.execute(SCALE, json!({"scaleX": 50, "amount": amount, "x": 150})).unwrap();
        let got = s.active().unwrap().doc.layer(id).unwrap().surface().unwrap().read_region(DST);
        let worst = got.iter().zip(&want).map(|(g, w)| (g - w).abs()).fold(0.0f32, f32::max);
        assert!(worst <= 1.0 / 255.0 + 1e-6, "amount {amount}: largest difference {worst}");
    }
}

/// When one side grows and the other shrinks, the size between them is never larger than the area before or after:
/// a 60000 x 1 layer scaled to 1 x 60000 at Amount 50 would otherwise carve through 30001 x 30001 px (about 14 GB).
#[test]
fn the_carved_size_between_opposite_axes_stays_within_the_larger_area() {
    for ((w, h), (nw, nh)) in [((60_000, 1), (1, 60_000)), ((10_000, 100), (100, 10_000)), ((600, 400), (300, 800))] {
        let bound = (w * h).max(nw * nh);
        for amount in [0.25, 0.5, 0.75] {
            let (cw, ch) = super::carve_size((w, h), (nw, nh), amount);
            assert!(cw * ch <= bound, "{w}x{h} -> {nw}x{nh} at {amount}: {cw}x{ch} is larger than {bound} px");
            assert!(cw >= 1 && ch >= 1);
        }
    }
}

/// Amount 0 and 100 carve to the old size and the new one, and sizes that only shrink or grow are not touched.
#[test]
fn the_carved_size_at_amount_0_and_100_is_the_old_and_the_new_size() {
    for ((w, h), (nw, nh)) in [((60_000, 1), (1, 60_000)), ((600, 400), (300, 400)), ((600, 400), (1200, 800))] {
        assert_eq!(super::carve_size((w, h), (nw, nh), 0.0), (w, h));
        assert_eq!(super::carve_size((w, h), (nw, nh), 1.0), (nw, nh));
    }
    assert_eq!(super::carve_size((600, 400), (300, 400), 0.5), (450, 400));
    assert_eq!(super::carve_size((600, 400), (1200, 800), 0.5), (900, 600));
}
