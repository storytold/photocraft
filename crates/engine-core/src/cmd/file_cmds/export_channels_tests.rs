//! #23913: one layer's own channel exports raw — its pixels with mask, effects, opacity and
//! blend stripped, or its mask surface as grayscale over the canvas.

use super::*;

/// A 20x15 document: `Art` (red over the whole canvas, right half masked away, half opacity,
/// Multiply) inside `Grp` (its own mask: left untouched at the reveal default, right painted
/// 0.25), over the white Background `file.new` makes.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 20, "height": 15, "name": "channels"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Art"})).unwrap();
    s.edit("channels", |doc, _| {
        let art = doc.layers.iter_mut().find(|l| l.name == "Art").expect("Art");
        let LayerContent::Raster(surface) = &mut art.content else { panic!("Art is a pixel layer") };
        let mut px = [0.0f32; 8];
        let k = photocraft_raster::from_rgba_into(&surface.format(), [1.0, 0.0, 0.0, 1.0], &mut px);
        surface.write_region(Rect::new(0, 0, 20, 15), &px[..k].repeat(20 * 15));
        art.opacity = 0.5;
        art.blend = photocraft_color::BlendMode::Multiply;
        let mut mask = photocraft_doc::LayerMask::reveal_all();
        mask.surface.write_region(Rect::new(10, 0, 20, 15), &vec![0.0f32; 10 * 15]);
        art.mask = Some(mask);

        let mut grp = Layer::group("Grp", vec![doc.layers.iter().find(|l| l.name == "Art").unwrap().clone()]);
        doc.layers.retain(|l| l.name != "Art");
        let mut gmask = photocraft_doc::LayerMask::reveal_all();
        gmask.surface.write_region(Rect::new(10, 0, 20, 15), &vec![0.25f32; 10 * 15]);
        grp.mask = Some(gmask);
        doc.layers.push(grp);
        Ok(())
    })
    .unwrap();
    s
}

fn layer_id(s: &Session, name: &str) -> u64 {
    fn find(layers: &[Layer], name: &str) -> Option<u64> {
        for l in layers {
            if l.name == name {
                return Some(l.id.0);
            }
            if let Some(children) = l.children()
                && let Some(id) = find(children, name)
            {
                return Some(id);
            }
        }
        None
    }
    find(&s.active().unwrap().doc.layers, name).unwrap_or_else(|| panic!("no layer {name}"))
}

/// Exports one channel and decodes the PNG back: `(red, green, blue, alpha)` at `(x, y)`.
fn channel_pixel(s: &Session, params: Value, x: i32, y: i32) -> [f32; 4] {
    let mut written = Vec::new();
    let files = export_layer_channels_with(s, &params, |name, bytes| {
        written.push((name.to_string(), bytes.to_vec()));
        Ok(())
    })
    .unwrap();
    assert_eq!(files.len(), 1);
    let (_, bytes) = &written[0];
    let doc = photocraft_io::import("x.png", bytes).unwrap().document;
    let LayerContent::Raster(surface) = &doc.layers[0].content else { panic!("one raster layer") };
    [0, 1, 2, 3].map(|c| surface.sample_channel(x, y, c))
}

#[test]
fn pixels_export_strips_mask_opacity_and_blend() {
    let s = session();
    let id = layer_id(&s, "Art");
    // Masked-away right half still exports its red, at full alpha: no mask, opacity or blend.
    assert_eq!(channel_pixel(&s, json!({"layer": id}), 5, 7), [1.0, 0.0, 0.0, 1.0]);
    assert_eq!(channel_pixel(&s, json!({"layer": id}), 15, 7), [1.0, 0.0, 0.0, 1.0]);
}

#[test]
fn mask_export_is_the_raw_channel_over_the_canvas() {
    let s = session();
    let art = layer_id(&s, "Art");
    // Untouched left reads the surface default (reveal); painted right reads its 0.
    assert_eq!(channel_pixel(&s, json!({"layer": art, "kind": "mask"}), 5, 7)[0], 1.0);
    assert_eq!(channel_pixel(&s, json!({"layer": art, "kind": "mask"}), 15, 7)[0], 0.0);

    // A group's mask exports the same way.
    let grp = layer_id(&s, "Grp");
    let left = channel_pixel(&s, json!({"layer": grp, "kind": "mask"}), 5, 7);
    let right = channel_pixel(&s, json!({"layer": grp, "kind": "mask"}), 15, 7);
    assert_eq!(left[0], 1.0);
    assert!((right[0] - 0.25).abs() < 0.01, "painted group mask value: {right:?}");

    // But a group has no pixels of its own.
    let e = export_layer_channels_with(&s, &json!({"layer": grp}), |_, _| Ok(())).unwrap_err();
    assert!(e.to_string().contains("no pixels of its own"), "{e}");
}

#[test]
fn channel_export_refuses_missing_layer_mask_and_kind() {
    let s = session();
    let bg = layer_id(&s, "Background");
    assert!(export_layer_channels_with(&s, &json!({"layer": 987654}), |_, _| Ok(())).unwrap_err().to_string().contains("no layer"));
    assert!(export_layer_channels_with(&s, &json!({"layer": bg, "kind": "mask"}), |_, _| Ok(())).unwrap_err().to_string().contains("has no mask"));
    let art = layer_id(&s, "Art");
    assert!(export_layer_channels_with(&s, &json!({"layer": art, "kind": "alpha"}), |_, _| Ok(())).is_err());
    assert!(export_layer_channels_with(&s, &json!({}), |_, _| Ok(())).is_err(), "layer is required");
}
