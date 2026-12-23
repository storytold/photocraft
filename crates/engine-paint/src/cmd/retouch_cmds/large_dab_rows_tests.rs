//! Large Dodge, Burn and Sponge dabs work their rows on several threads. Each pixel must come out as
//! when the same dab is laid in pieces small enough to stay on one thread.

use photocraft_geom::Point;
use photocraft_paint::StrokePoint;

use super::*;

/// `fp` cut into pieces of at most `side` pixels each way.
fn pieces(fp: &Footprint, side: i32) -> Vec<Footprint> {
    let mut out = Vec::new();
    for y0 in (fp.rect.y0..fp.rect.y1).step_by(side as usize) {
        for x0 in (fp.rect.x0..fp.rect.x1).step_by(side as usize) {
            let rect = Rect::new(x0, y0, x0 + side, y0 + side).intersect(&fp.rect);
            let cov = (rect.y0..rect.y1).flat_map(|y| (rect.x0..rect.x1).map(move |x| fp.at(x, y))).collect();
            out.push(Footprint { rect, cov, ..fp.clone() });
        }
    }
    out
}

#[test]
fn a_large_dab_tones_each_pixel_as_its_small_pieces_do() {
    let brush = BrushSettings { size: 150.0, hardness: 0.3, ..BrushSettings::default() };
    let template = photocraft_paint::dabs(&Stroke { points: vec![StrokePoint::new(0.0, 0.0, 1.0)], brush })[0];
    let range = ToneRange::Midtones;
    let tone = |burn| DabTool::Tone { burn, range, exposure: 0.6, protect: true, single: false, alt_swap: false };
    let sponge = DabTool::Sponge { saturate: true, vibrance: true, flow: 0.7, single: false };
    let fmt = PixelFormat::RGBA8;
    // Left of and above the origin, and cut off by the working copy on three sides.
    let area = Rect::new(-90, -70, 120, 95);
    let mut before = Region::new(area, fmt.channels());
    for (i, v) in before.data.iter_mut().enumerate() {
        *v = ((i * 73 + i / 840 * 19) % 113) as f32 / 112.0;
    }
    // The last dabs are ones the airbrush's clock lays on pixels the stroke has filled.
    let laid = [(-20.0, 5.0, false), (45.0, 30.0, false), (0.0, 10.0, true), (0.0, 10.0, true), (0.0, 10.0, true)];
    for (name, tool) in [("dodge", tone(false)), ("burn", tone(true)), ("sponge", sponge)] {
        let (mut whole, mut cut) = (before.clone(), before.clone());
        let (mut on_whole, mut on_cut) = (tool.effect(fmt, 0.25, true), tool.effect(fmt, 0.25, true));
        for (index, (x, y, timed)) in laid.into_iter().enumerate() {
            let dab = photocraft_paint::Dab { center: Point::new(x, y), timed, ..template };
            let fp = photocraft_paint::retouch::footprint(&dab, index, 0.3);
            assert!(worth_threads(fp.rect.intersect(&area)), "{name}: the dab is a large one");
            on_whole(&mut whole, &fp);
            for piece in pieces(&fp, 40) {
                assert!(!worth_threads(piece.rect));
                on_cut(&mut cut, &piece);
            }
        }
        assert_ne!(whole, before, "{name}: the dabs change pixels");
        assert!(whole == cut, "{name}: a large dab differs from its pieces");
    }
}
