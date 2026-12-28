use super::*;

/// Hard black and white detail, one pixel wide in places.
fn white(x: u32, y: u32) -> bool {
    !(x * 7 + y * 5 + x * y).is_multiple_of(3)
}

#[test]
fn bitmap_output_resolution_takes_whole_source_pixels() {
    for (w, h, ppi, nw, nh) in
        [(192u32, 128u32, 36, 96u32, 64u32), (192, 128, 100, 267, 178), (192, 128, 144, 384, 256), (192, 128, 216, 576, 384), (122, 80, 100, 169, 111)]
    {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": w, "height": h, "depth": 8, "mode": "grayscale"})).unwrap();
        s.edit("setup", |doc, active| {
            doc.resolution_dpi = 72.0;
            let b = doc.bounds();
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            let fmt = surf.format();
            let mut data = Vec::new();
            for y in 0..h {
                for x in 0..w {
                    let v = if white(x, y) { 1.0 } else { 0.0 };
                    data.extend(photocraft_raster::from_rgba(&fmt, [v, v, v, 1.0]));
                }
            }
            surf.write_region(b, &data);
            Ok(())
        })
        .unwrap();
        s.execute("image.mode.bitmap", json!({"method": "threshold", "resolution": ppi})).unwrap();
        let d = &s.active().unwrap().doc;
        assert_eq!((d.size.width, d.size.height), (nw, nh), "{ppi}");
        let surf = d.layers[0].surface().unwrap();
        // The source pixel under each output pixel's centre.
        let source = |i: u32, from: u32, to: u32| (2 * i + 1) * from / (2 * to);
        for y in 0..nh {
            for x in 0..nw {
                let expected = white(source(x, w, nw), source(y, h, nh));
                assert_eq!(surf.pixel(x as i32, y as i32)[0] > 0.5, expected, "{ppi} ppi at {x},{y}");
            }
        }
    }
}
