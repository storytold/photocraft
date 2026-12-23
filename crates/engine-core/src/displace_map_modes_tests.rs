//! Displace reads a CMYK or Lab map by its own first two channels (#29500).

use photocraft_geom::Rect;
use serde_json::json;

/// The pixel at (128, 128) after displacing an image whose red and green are each pixel's own
/// position by a map of `mode` filled with `fill`, read from the open document, one `layer` of it
/// or a `file`; `smart` displaces a smart object.
fn displaced(mode: &str, fill: &[f32], percent: i32, source: &str, smart: bool) -> [i32; 2] {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 256, "height": 256})).unwrap();
    s.edit("positions", |doc, _| {
        let bg = doc.layers[0].id;
        let surface = doc.layer_mut(bg).unwrap().surface_mut().unwrap();
        for k in 0..256 {
            let v = k as f32 / 255.0;
            surface.fill_rect(Rect::new(k, 0, k + 1, 256), &[v, 0.0, 0.0, 1.0]);
        }
        let mut data = surface.read_region(Rect::new(0, 0, 256, 256));
        for (i, p) in data.chunks_exact_mut(4).enumerate() {
            p[1] = (i / 256) as f32 / 255.0;
        }
        surface.write_region(Rect::new(0, 0, 256, 256), &data);
        Ok(())
    })
    .unwrap();
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": mode})).unwrap();
    let mut layer = 0;
    s.edit("map", |doc, _| {
        let bg = doc.layers[0].id;
        layer = bg.0;
        doc.layer_mut(bg).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 8, 8), fill);
        Ok(())
    })
    .unwrap();
    let mut params = json!({"horizontal": percent, "vertical": percent, "fit": "stretch", "undefinedAreas": "repeat"});
    let file = std::env::temp_dir().join(format!("photocraft-displace-map-{mode}-{percent}-{smart}-{}.psd", std::process::id()));
    if source == "file" {
        std::fs::write(&file, photocraft_io::export(&s.active().unwrap().doc, "psd", &Default::default()).unwrap().bytes).unwrap();
        params["mapPath"] = json!(file.to_string_lossy());
    } else {
        params["mapDocument"] = json!(1);
    }
    if source == "layer" {
        params["mapLayer"] = json!(layer);
    }
    s.set_active(0);
    if smart {
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    }
    s.execute("filter.distort.displace", params).unwrap();
    std::fs::remove_file(&file).ok();
    let p = photocraft_compose::render(&s.active().unwrap().doc, Rect::new(128, 128, 129, 129)).into_px()[0];
    [(p[0] * 255.0).round() as i32, (p[1] * 255.0).round() as i32]
}

#[test]
fn cmyk_and_lab_maps_shift_by_their_own_channels() {
    let neutral = 128.0 / 255.0;
    for (source, smart) in [("document", false), ("layer", false), ("file", false), ("document", true), ("file", true)] {
        let at = |mode: &str, fill: &[f32], percent: i32| displaced(mode, fill, percent, source, smart);
        // White Lab: full lightness shifts across, a neutral a doesn't shift down.
        assert_eq!(at("lab", &[1.0, neutral, neutral, 1.0], 10), [141, 128], "white Lab, {source}, smart {smart}");
        // No cyan is the positive end across, full magenta the negative end down.
        assert_eq!(at("cmyk", &[0.0, 1.0, 0.5, 0.0, 1.0], 100), [255, 0], "magenta and yellow, {source}, smart {smart}");
        assert_eq!(at("cmyk", &[1.0, 0.0, 0.0, 0.0, 1.0], 100), [0, 255], "cyan, {source}, smart {smart}");
        // An RGB map still shifts by red and green.
        assert_eq!(at("rgb", &[1.0, 0.0, 0.5, 1.0], 100), [255, 0], "RGB, {source}, smart {smart}");
    }
}
