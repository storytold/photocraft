//! Merge to HDR Pro's Remove ghosts leaves areas that did not move as they are when the frames
//! come from the Exposure adjustment (#15236), as well as the moved patch coming from the base.

#![cfg(not(target_arch = "wasm32"))]

use super::*;

const W: usize = 300;
const H: usize = 200;

/// The #14020 scene as 8-bit levels: a grey ramp (y 0-99), a mid-grey band, and red, green, blue,
/// white and black 60 x 60 patches at y 120-179. `ghost`: the white patch 30 px right, no black.
fn scene(ghost: bool) -> Vec<[f32; 4]> {
    (0..W * H)
        .map(|i| {
            let (x, y) = (i % W, i / W);
            let c = if y < 100 {
                let v = ((x / 10) as f32 * 10.0 / 299.0).min(1.0);
                [v, v, v]
            } else if !(120..180).contains(&y) {
                [0.5; 3]
            } else {
                let (white, black) = if ghost { (210..270, 300..300) } else { (180..240, 240..300) };
                match x {
                    _ if white.contains(&x) => [1.0; 3],
                    _ if black.contains(&x) => [0.0; 3],
                    0..60 => [0.8, 0.05, 0.05],
                    60..120 => [0.05, 0.8, 0.05],
                    120..180 => [0.05, 0.05, 0.8],
                    _ => [0.5; 3],
                }
            };
            [c[0], c[1], c[2], 1.0]
        })
        .collect()
}

fn frame(px: &[[f32; 4]]) -> Document {
    let mut d = Document::new("frame", Size::new(W as u32, H as u32), ColorMode::Rgb, SampleType::U8);
    let fmt = d.pixel_format();
    let n = fmt.channels();
    let mut data = vec![0.0f32; W * H * n];
    for (q, o) in px.iter().zip(data.chunks_exact_mut(n)) {
        photocraft_raster::from_rgba_into(&fmt, *q, o);
    }
    let mut surf = Surface::new(fmt);
    surf.write_region(Rect::new(0, 0, W as i32, H as i32), &data);
    d.layers.push(Layer::new("Background", LayerContent::Raster(surf)));
    d
}

/// The merge's 8-bit result (EVs -2, 0, +2 made with the Exposure adjustment, the +2 frame with
/// the moved patch), as levels per pixel.
fn merged(remove_ghosts: bool) -> Vec<[i32; 3]> {
    let mut s = crate::session();
    for (px, ev) in [(scene(false), -2.0), (scene(false), 0.0), (scene(true), 2.0)] {
        s.add_document(frame(&px), None);
        if ev != 0.0 {
            s.execute("image.adjustments.exposure", json!({"exposure": ev})).unwrap();
        }
    }
    let r = s
        .execute(
            "file.automate.mergeToHdrPro",
            json!({"useOpenDocuments": true, "exposures": [-2, 0, 2], "removeGhosts": remove_ghosts, "ghostBase": 0, "mode": "8", "method": "exposureGamma"}),
        )
        .unwrap();
    assert!(r["document"].as_u64().is_some());
    let d = &s.active().unwrap().doc;
    let surf = d.layers[0].surface().unwrap();
    (0..W * H)
        .map(|i| {
            let q = surf.rgba((i % W) as i32, (i / W) as i32);
            [0, 1, 2].map(|c| (q[c] * 255.0).round() as i32)
        })
        .collect()
}

#[test]
fn unmoved_areas_keep_their_levels_with_frames_made_by_the_exposure_adjustment() {
    let (on, off) = (merged(true), merged(false));
    // The ramp and the red, green and blue patches: nothing moved there.
    let unmoved = |i: usize| (i % W < 170 && i / W >= 110) || i / W < 100;
    let worst = (0..W * H).filter(|&i| unmoved(i)).map(|i| (0..3).map(|c| (on[i][c] - off[i][c]).abs()).max().unwrap()).max().unwrap();
    assert!(worst <= 2, "an unmoved pixel changed by {worst} levels");
}
