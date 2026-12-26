//! #19259: in Indexed and Bitmap documents a Brush dab is a hard, aliased disc as wide as its tip,
//! wherever it lands, with no in-between colours.

use super::*;
use photocraft_doc::ColorTable;
use serde_json::json;

const WHITE: [f32; 4] = [1.0; 4];
const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

/// A white 100 × 80 document. The Indexed one's table has grays between black and white, which a
/// partly covered pixel would snap to.
fn session(mode: &str) -> Session {
    let mut s = crate::session();
    if mode == "bitmap" {
        s.execute("file.new", json!({"width": 100, "height": 80, "mode": "bitmap", "depth": 1, "background": "white"})).unwrap();
        return s;
    }
    s.execute("file.new", json!({"width": 100, "height": 80, "background": "white"})).unwrap();
    s.edit("test gray table", |doc, _| {
        doc.mode = photocraft_color::ColorMode::Indexed;
        doc.color_table = Some(ColorTable { colors: vec![[255; 3], [192; 3], [128; 3], [64; 3], [0; 3]], transparent: None });
        Ok(())
    })
    .unwrap();
    s
}

fn surface(s: &Session) -> Surface {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().clone()
}

/// The painted pixels of row `y`, after checking that the whole canvas is only white and black.
fn painted_width(s: &Session, y: i32, case: &str) -> usize {
    let surf = surface(s);
    for y in 0..80 {
        for x in 0..100 {
            let c = surf.rgba(x, y);
            assert!(c == WHITE || c == BLACK, "{case}: pixel ({x}, {y}) is in between: {c:?}");
        }
    }
    (0..100).filter(|&x| surf.rgba(x, y) == BLACK).count()
}

#[test]
fn indexed_and_bitmap_brush_dabs_match_the_requested_diameter() {
    for mode in ["indexed", "bitmap"] {
        for size in [21, 61] {
            for hardness in [0.0, 1.0] {
                for at in [[50.0, 40.0], [50.5, 40.5], [50.3, 40.2]] {
                    let mut s = session(mode);
                    s.execute(
                        "paint.stroke",
                        json!({"points": [at], "size": size, "color": "#000000", "opacity": 1.0, "brush": {"hardness": hardness}, "seed": 19259}),
                    )
                    .unwrap();
                    let case = format!("{mode}, size {size}, hardness {hardness}, at {at:?}");
                    assert_eq!(painted_width(&s, 40, &case), size as usize, "{case}");
                }
            }
        }
    }
}

/// Pen Pressure for Opacity is part of the 50 % switch: a light dab paints nothing and a firm one
/// paints fully, never a blend, and the live stroke shows the same.
#[test]
fn pen_pressure_opacity_paints_fully_or_not_at_all() {
    for mode in ["indexed", "bitmap"] {
        for (pressure, paints) in [(0.25, false), (0.75, true)] {
            let mut s = session(mode);
            let params = json!({"points": [[50, 40, pressure]], "size": 21, "color": "#000000", "opacity": 1.0,
                "brush": {"hardness": 1.0, "pressureOpacity": true, "pressureSize": false}, "smoothing": 0, "seed": 19259});
            let live = LiveStroke::begin(&s, &params).unwrap();
            let id = s.active().unwrap().active_layer.unwrap();
            let shown = live.doc.layer(id).unwrap().surface().unwrap().clone();
            s.execute("paint.stroke", params).unwrap();
            let case = format!("{mode}, pressure {pressure}");
            assert_eq!(painted_width(&s, 40, &case) > 0, paints, "{case}");
            let done = surface(&s);
            for x in 0..100 {
                assert_eq!(shown.rgba(x, 40), done.rgba(x, 40), "{case}: the live stroke agrees at {x}");
            }
        }
    }
}

/// Roundness dynamics held at a full circle by their minimum still paint the full-width disc.
#[test]
fn roundness_dynamics_with_a_full_minimum_keep_the_disc() {
    for roundness in [json!({"jitter": 1.0, "minimum": 1.0}), json!({"control": "penPressure", "minimum": 1.0})] {
        let mut s = session("indexed");
        s.execute(
            "paint.stroke",
            json!({"points": [[50, 40, 0.3]], "size": 21, "color": "#000000", "opacity": 1.0, "seed": 19259,
                "brush": {"hardness": 1.0, "pressureSize": false, "shapeDynamics": {"enabled": true, "roundness": roundness}}}),
        )
        .unwrap();
        let case = format!("roundness {roundness}");
        assert_eq!(painted_width(&s, 40, &case), 21, "{case}");
    }
}

/// A squashed tip keeps its Roundness and always paints: a small one is flatter than it is wide, and
/// a thin one shows on a pixel row and on the boundary of two.
#[test]
fn squashed_tips_keep_their_roundness_and_their_paint() {
    let painted = |size: i32, roundness: f32, at: [f64; 2]| {
        let mut s = session("indexed");
        s.execute(
            "paint.stroke",
            json!({"points": [at], "size": size, "color": "#000000", "opacity": 1.0,
                "brush": {"hardness": 1.0, "roundness": roundness, "angle": 0.0}, "seed": 19259}),
        )
        .unwrap();
        let surf = surface(&s);
        let wide = (0..100).filter(|&x| surf.rgba(x, 40) != WHITE).count();
        let tall = (0..80).filter(|&y| surf.rgba(50, y) != WHITE).count();
        (wide, tall)
    };
    for (size, roundness) in [(3, 0.4), (10, 0.1)] {
        let (wide, tall) = painted(size, roundness, [50.5, 40.5]);
        assert!(tall > 0 && tall < wide, "size {size}, roundness {roundness}: {wide} wide, {tall} tall");
    }
    for (size, roundness) in [(2, 0.1), (2, 0.4), (3, 0.1)] {
        let (wide, _) = painted(size, roundness, [50.0, 40.0]);
        assert!(wide > 0, "size {size}, roundness {roundness} paints on a pixel boundary");
    }
}

/// A Dual Brush, a Texture and Wet Edges thin the coverage of a round tip. It stays partial paint: the
/// 50 % switch would drop the pixels it covers by less than half.
#[test]
fn thinned_dabs_keep_their_partial_paint() {
    let dual = |b: &mut BrushSettings| {
        b.dual_brush.enabled = true;
        b.dual_brush.size = 40.0;
        b.dual_brush.tip = TipShape::Sampled(photocraft_paint::GrayTile::from_fn(8, 8, |_, _| 0.4));
    };
    let texture = |b: &mut BrushSettings| {
        b.texture.enabled = true;
        b.texture.depth = 1.0;
        b.texture.contrast = -1.0;
    };
    let wet = |b: &mut BrushSettings| b.wet_edges = true;
    type Thin = fn(&mut BrushSettings);
    let cases: [(&str, Thin); 3] = [("dual brush", dual), ("texture", texture), ("wet edges", wet)];
    for (case, thin) in cases {
        let mut s = session("indexed");
        thin(&mut s.tools.brush);
        s.execute("paint.stroke", json!({"points": [[50, 40]], "size": 21, "color": "#000000", "opacity": 1.0, "seed": 19259})).unwrap();
        let centre = surface(&s).rgba(50, 40);
        assert!(centre != WHITE && centre != BLACK, "{case}: the centre is partly covered: {centre:?}");
    }
}
