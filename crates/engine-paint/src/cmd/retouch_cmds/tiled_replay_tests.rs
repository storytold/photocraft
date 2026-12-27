//! A diagonal replay must keep the same pixels across tile seams, repeated dabs and canvas edges.

use super::*;
use crate::retouch_cmds::tests::{paint_layer, session};
use photocraft_paint::retouch::dab_stroke_area;

#[test]
fn tiled_replay_matches_dense_dabs_with_a_partial_selection() {
    for depth in [8, 32] {
        let mut s = session(640, 512, depth, "rgb");
        s.execute("layer.new.layer", json!({})).unwrap();
        paint_layer(&mut s, |x, y| {
            let t = ((x * 13 + y * 17) % 31) as f32 / 31.0;
            [t, 1.0 - t, 0.5, 0.2 + 0.7 * t]
        });
        let st = s.active().unwrap();
        let pre = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
        let mask = Surface::with_default(PixelFormat::GRAY8, &[0.65]);
        for cmd in ["paint.dodge", "paint.burn", "paint.sponge", "paint.blur", "paint.sharpen", "paint.smudge"] {
            let p = json!({"points": [[-3, 0], [630, 512], [540, 440]], "size": 12, "spacing": 210, "hardness": 100, "opacity": 71});
            let (stroke, _) = parse_brush(&s, &p, cmd).unwrap();
            let (tool, _) = DabTool::parse(&s, cmd, &p, &stroke).unwrap();
            let neighborhood = tool.neighborhood();
            let halo = neighborhood.halo();
            let area = dab_stroke_area(&stroke, halo);
            let effect = || tool.effect(pre.format(), stroke.brush.spacing, false);
            let (mut dense, mut tiled) = (pre.clone(), pre.clone());
            let lock = depth == 32;
            let expected = apply_dab_stroke(&mut dense, &stroke, Some(&mask), lock, halo, effect()).unwrap();
            let actual = neighborhood.try_tiled(&mut tiled, &stroke, Some(&mask), lock, area, &mut effect());
            assert_eq!(actual, Some(expected), "{cmd} at {depth} bits should use tiles");
            let pixels = dense.read_region(expected);
            assert!(pixels != pre.read_region(expected), "{cmd} should change the layer at {depth} bits");
            assert!(pixels == tiled.read_region(expected), "{cmd} at {depth} bits");
        }
    }
}
