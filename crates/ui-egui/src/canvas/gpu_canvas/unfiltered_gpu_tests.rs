//! #9831: with View › Pixel Art Preview on, the GPU canvas shows a stored texel per device pixel at any zoom, never a
//! filtered average, so a picture of only black and white pixels (a Threshold preview) stays black and white zoomed
//! out. Drawn through the production callback and shader on a real device, with synthetic pixels.

use super::*;
use photocraft_compose::Buffer;
use photocraft_doc::SampleType;
use photocraft_geom::Rect;

/// Side of the test document, in document pixels.
const SIDE: u32 = 64;
/// Side of each drawn cell, in device pixels; the view centre is its centre.
const CELL: usize = 160;

/// A fine binary texture: single black and white pixels in an irregular pattern, as Threshold leaves a photograph.
fn texture() -> Buffer {
    let mut buf = Buffer::filled(Rect::from_xywh(0, 0, SIDE, SIDE), [0.0, 0.0, 0.0, 1.0]);
    for (i, px) in buf.px.iter_mut().enumerate() {
        let (x, y) = (i % SIDE as usize, i / SIDE as usize);
        if (x * 3 + y * 5) % 7 < 3 {
            *px = [1.0, 1.0, 1.0, 1.0];
        }
    }
    buf
}

#[test]
fn an_unfiltered_view_shows_only_stored_texels_at_any_zoom() {
    let _gpu = photocraft_testkit::gpu_lock();
    let rs = std::panic::catch_unwind(|| egui_kittest::wgpu::create_render_state(wgpu_setup(), Default::default()));
    let Ok(rs) = rs else {
        eprintln!("skipping unfiltered canvas readback: no GPU adapter");
        return;
    };
    let gpu = GpuCanvas::new(&rs);
    gpu.upload_buffer_full(1, &texture(), SampleType::U8);
    // Zoomed out (mip chain), the reporter's 17.5 %, and magnified off a whole number (bilinear).
    let mut cases = Vec::new();
    for zoom in [0.25f32, 0.175, 0.4, 1.5] {
        for unfiltered in [false, true] {
            cases.push((zoom, unfiltered));
        }
    }
    let center = [SIDE as f32 / 2.0, SIDE as f32 / 2.0];
    let draws: Vec<ViewParams> = cases
        .iter()
        .map(|&(zoom, unfiltered)| ViewParams {
            doc: 1,
            doc_size: [SIDE, SIDE],
            zoom,
            center,
            rotation: 0.0,
            view_key: 1,
            display: 0,
            output: 0,
            hdr: None,
            unfiltered,
        })
        .collect();
    let renderer = egui_kittest::wgpu::WgpuTestRenderer::from_render_state(rs);
    let cell = CELL as f32;
    let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(cell, cell * cases.len() as f32)).with_pixels_per_point(1.0).renderer(renderer).build_ui(
        move |ui| {
            let o = ui.ctx().content_rect().min;
            for (i, params) in draws.iter().enumerate() {
                let at = egui::Rect::from_min_size(o + egui::vec2(0.0, i as f32 * cell), egui::vec2(cell, cell));
                GpuCanvas::paint(ui.painter(), at, ViewParams { view_key: i as u64 + 1, ..*params });
            }
        },
    );
    h.run_steps(2);
    let img = h.render().expect("render");
    assert!(gpu.health.is_ok(), "{:?}", gpu.fault());
    for (i, &(zoom, unfiltered)) in cases.iter().enumerate() {
        // The picture's pixels, one pixel in from its edges.
        let half = (SIDE as f32 * zoom / 2.0).floor() as usize - 1;
        let (lo, hi) = (CELL / 2 - half, CELL / 2 + half);
        let mut grey = 0;
        let (mut black, mut white) = (false, false);
        for y in lo..hi {
            for x in lo..hi {
                let v = img.get_pixel(x as u32, (i * CELL + y) as u32).0[0];
                black |= v < 16;
                white |= v > 239;
                grey += usize::from((16..240).contains(&v));
            }
        }
        if unfiltered {
            assert_eq!(grey, 0, "zoom {zoom}, unfiltered: every pixel is a stored black or white texel");
            assert!(black && white, "zoom {zoom}, unfiltered: the texture's pixels show, not one flat colour");
        } else {
            assert!(grey > 0, "zoom {zoom}, filtered: the default view still blends neighbouring texels");
        }
    }
}
