//! #24460: zoomed out between two mip levels, a screen pixel shows the average of the texels it
//! covers on the finer level, not a blend with the coarser one that blurs detail the view can
//! still show. Drawn through the production callback and shader on a real device, with synthetic
//! pixels.

use super::*;
use photocraft_compose::Buffer;
use photocraft_doc::SampleType;
use photocraft_geom::Rect;

/// Screen pixels across the drawn document.
const SHOWN: usize = 32;
/// Side of each drawn cell, in device pixels; its centre is the view centre.
const CELL: usize = 64;

/// Black and white vertical stripes `stripe` document pixels wide, black first.
fn stripes(side: u32, stripe: usize) -> Buffer {
    let mut buf = Buffer::filled(Rect::from_xywh(0, 0, side, side), [0.0, 0.0, 0.0, 1.0]);
    for (i, px) in buf.px.iter_mut().enumerate() {
        if (i % side as usize / stripe) % 2 == 1 {
            *px = [1.0, 1.0, 1.0, 1.0];
        }
    }
    buf
}

#[test]
fn zoomed_out_between_levels_keeps_the_detail_a_pixel_covers() {
    let _gpu = photocraft_testkit::gpu_lock();
    let rs = std::panic::catch_unwind(|| egui_kittest::wgpu::create_render_state(wgpu_setup(), Default::default()));
    let Ok(rs) = rs else {
        eprintln!("skipping zoomed-out readback: no GPU adapter");
        return;
    };
    let gpu = GpuCanvas::new(&rs);
    // Zoom 1 / stripe: one stripe per screen pixel. 1 / 3 lies between mip levels 1 and 2, 1 / 6
    // between 2 and 3. The document's screen pixels start on a whole pixel of the cell, so each
    // one covers exactly one stripe. The finer level has already averaged stripe edges into some
    // of its texels, so a pixel keeps a sixth of its neighbour's colour; the old blend with the
    // coarser level kept far more.
    let cases = [3usize, 6];
    let mut draws = Vec::new();
    for (i, &stripe) in cases.iter().enumerate() {
        let side = (SHOWN * stripe) as u32;
        let key = i as u64 + 1;
        gpu.upload_buffer_full(key, &stripes(side, stripe), SampleType::U8);
        let center = [side as f32 / 2.0; 2];
        let zoom = 1.0 / stripe as f32;
        draws.push(ViewParams {
            doc: key,
            doc_size: [side, side],
            zoom,
            center,
            rotation: 0.0,
            view_key: key,
            display: 0,
            output: 0,
            hdr: None,
            unfiltered: false,
        });
    }
    let renderer = egui_kittest::wgpu::WgpuTestRenderer::from_render_state(rs);
    let cell = CELL as f32;
    let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(cell * cases.len() as f32, cell)).with_pixels_per_point(1.0).renderer(renderer).build_ui(
        move |ui| {
            let o = ui.ctx().content_rect().min;
            for (i, params) in draws.iter().enumerate() {
                GpuCanvas::paint(ui.painter(), egui::Rect::from_min_size(o + egui::vec2(i as f32 * cell, 0.0), egui::vec2(cell, cell)), *params);
            }
        },
    );
    h.run_steps(2);
    let img = h.render().expect("render");
    assert!(gpu.health.is_ok(), "{:?}", gpu.fault());
    let first = CELL / 2 - SHOWN / 2;
    for (i, stripe) in cases.iter().enumerate() {
        for y in [first + 2, CELL / 2, first + SHOWN - 3] {
            // The outer columns meet the document's edge; the stripes inside it are each one pixel.
            for x in first + 1..first + SHOWN - 1 {
                let v = img.get_pixel((i * CELL + x) as u32, y as u32).0[0];
                if (x - first) % 2 == 1 {
                    assert!(v > 191, "zoom 1/{stripe}: pixel {x} covers a white stripe and shows {v}");
                } else {
                    assert!(v < 64, "zoom 1/{stripe}: pixel {x} covers a black stripe and shows {v}");
                }
            }
        }
    }
}
