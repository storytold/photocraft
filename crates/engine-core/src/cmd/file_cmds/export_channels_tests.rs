//! #23913: one layer's own channel exports raw — its pixels with mask, effects, opacity and
//! blend stripped, or its mask surface as grayscale over the canvas.

use super::*;
use photocraft_color::SampleType;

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
    surface.rgba(x, y)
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

/// #23913 review: a present non-string `kind` or `format` is an error, never a silent fallback
/// to pixels/PNG (the bridge handler rejects it too); a sparse mask with two distant held tiles
/// exports its values without materialising the tiles between them.
#[test]
fn non_string_params_refuse_and_a_sparse_mask_exports_its_tiles() {
    let mut s = session();
    for bad in [
        json!({"layer": layer_id(&s, "Grp"), "kind": 5}),
        json!({"layer": layer_id(&s, "Grp"), "kind": true}),
        json!({"layer": layer_id(&s, "Grp"), "format": 5}),
        json!({"layer": layer_id(&s, "Grp"), "format": null}),
        json!({"layer": layer_id(&s, "Grp"), "kind": {"x": 1}}),
    ] {
        assert!(export_layer_channels_with(&s, &bad, |_, _| Ok(())).is_err(), "{bad} must be refused");
    }

    // A 1024 x 1024 document (4 x 4 tiles): a mask painted only in the top-left and bottom-right
    // tiles has two distant held tiles and a default-reveal gap of 14 tiles between them.
    s.execute("file.new", json!({"width": 1024, "height": 1024, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Sparse"})).unwrap();
    let source = {
        let mut source: Option<Surface> = None;
        s.edit("channels", |doc, _| {
            let l = doc.layers.iter_mut().find(|l| l.name == "Sparse").expect("Sparse");
            let mut mask = photocraft_doc::LayerMask::reveal_all();
            mask.surface.write_pixel(0, 0, &[0.25]);
            mask.surface.write_pixel(1023, 1023, &[0.75]);
            source = Some(mask.surface.clone());
            l.mask = Some(mask);
            Ok(())
        })
        .unwrap();
        source.unwrap()
    };
    assert_eq!(source.tile_count(), 2, "the fixture holds exactly two distant tiles");
    let fmt = PixelFormat::new(ColorMode::Grayscale, SampleType::U8, true);
    let exported = mask_export_surface(&source, fmt, Rect::new(0, 0, 1024, 1024)).unwrap();
    assert_eq!(exported.tile_count(), 2, "only the two held tiles are materialised, not the gap");
    // The exported mask decodes to the two painted values with the default reveal between them.
    let id = layer_id(&s, "Sparse");
    let top = channel_pixel(&s, json!({"layer": id, "kind": "mask"}), 0, 0);
    let bottom = channel_pixel(&s, json!({"layer": id, "kind": "mask"}), 1023, 1023);
    let middle = channel_pixel(&s, json!({"layer": id, "kind": "mask"}), 512, 512);
    assert!((top[0] - 0.25).abs() < 0.02, "top-left painted value: {top:?}");
    assert!((bottom[0] - 0.75).abs() < 0.02, "bottom-right painted value: {bottom:?}");
    assert_eq!(middle[0], 1.0, "the untouched default fills the gap: {middle:?}");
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

/// An Indexed document's black/white palette must not be applied to a mask export (0.25 stays
/// 0.25, not the nearest palette colour), and the exported layer's pixels stay RGB.
#[test]
fn indexed_document_exports_the_mask_and_pixels_without_its_palette() {
    let mut s = session();
    // Indexed Color flattens the document into one layer; a layer added afterwards has a mask
    // painted 0.25 on its left half.
    s.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "blackWhite", "dither": "none", "transparency": false})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Masked"})).unwrap();
    s.edit("channels", |doc, _| {
        let l = doc.layers.iter_mut().find(|l| l.name == "Masked").expect("Masked");
        let LayerContent::Raster(surface) = &mut l.content else { panic!("Masked is a pixel layer") };
        let mut px = [0.0f32; 8];
        let k = photocraft_raster::from_rgba_into(&surface.format(), [0.5, 0.5, 0.5, 1.0], &mut px);
        surface.write_region(Rect::new(0, 0, 20, 15), &px[..k].repeat(20 * 15));
        let mut mask = photocraft_doc::LayerMask::reveal_all();
        mask.surface.write_region(Rect::new(5, 0, 15, 15), &vec![0.25f32; 10 * 15]);
        l.mask = Some(mask);
        Ok(())
    })
    .unwrap();
    let id = layer_id(&s, "Masked");
    // 0.25 is far from both black (0) and white (1) in the palette: without the fix the palette
    // lookup turns it black.
    let mask = channel_pixel(&s, json!({"layer": id, "kind": "mask"}), 10, 7);
    assert!((mask[0] - 0.25).abs() < 0.02, "mask value kept: {mask:?}");
    let pixels = channel_pixel(&s, json!({"layer": id}), 10, 7);
    assert!((pixels[0] - 0.5).abs() < 0.02 && (pixels[1] - 0.5).abs() < 0.02, "layer gray kept, not palette-mapped: {pixels:?}");
}

/// #23913 review: a mask export's peak memory is bounded before any tile is allocated; the
/// serialized global-state test `layer_mask_export_that_does_not_fit_the_memory_gate_is_refused`
/// in `crates/engine/tests/global_state/memory_gate.rs` sets the process-wide memory simulation
/// inside its lock and checks the refusal there.
/// #23913 review: only raster image formats can be written, and the path's extension chooses the
/// encoder unless `format` names the same format.
#[test]
fn channel_export_format_follows_the_path_extension() {
    let s = session();
    let art = layer_id(&s, "Art");
    // `path` is the automation argument; the engine core sees the format the caller resolved.
    let jpg = layer_channel_format("x.jpg", None).unwrap();
    assert_eq!(jpg, "jpg");
    let mut written = Vec::new();
    export_layer_channels_with(&s, &json!({"layer": art, "format": jpg}), |_name, bytes| {
        written.push(bytes.to_vec());
        Ok(())
    })
    .unwrap();
    assert!(written[0].starts_with(b"\xff\xd8\xff"), "a .jpg path writes JPEG bytes, not PNG");

    // A stated format must agree with the path's extension.
    assert!(layer_channel_format("x.png", Some("jpg")).is_err(), "png and jpg disagree");
    assert_eq!(layer_channel_format("x.jpeg", Some("jpg")).unwrap(), "jpg", "jpeg and jpg name one format");
    assert_eq!(layer_channel_format("x", None).unwrap(), "png", "no extension falls back to png");

    // Layered and document formats are refused, never written under an image name.
    for bad in ["psd", "psb", "pcraft", "ora", "pdf", "svg", "txt"] {
        let refused = export_layer_channels_with(&s, &json!({"layer": art, "format": bad}), |_, _| Ok(()));
        assert!(refused.is_err(), "{bad} must not be written by the channel export");
    }
    // The refusal names the method clients can call.
    let error = export_layer_channels_with(&s, &json!({"layer": art, "kind": "nope"}), |_, _| Ok(())).unwrap_err().to_string();
    assert!(error.contains("layer.exportChannel"), "the error names the RPC method: {error}");
}

/// #23913 review: the memory bound holds on native targets too, where the web headroom probe
/// always passes. A mask held on 40,000 tiles reaches the 16-bit depth's 4 bytes per pixel:
/// 40,000 * 256 * 256 * 4 = 10 GiB of output, past the dense budget, while the mask itself is
/// built from one shared solid tile so the fixture costs almost nothing.
#[test]
fn a_dense_mask_past_the_native_dense_budget_is_refused() {
    use photocraft_geom::{TILE_SIZE, TileCoord};
    let mut s = session();
    let tiles = 200i32; // 200 x 200 = 40,000 tiles; 51,200 x 51,200 px canvas.
    let side = u32::try_from(tiles).unwrap() * TILE_SIZE as u32;
    s.execute("file.new", json!({"width": side, "height": side, "background": "transparent", "depth": 16})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Dense"})).unwrap();
    s.edit("channels", |doc, _| {
        let l = doc.layers.iter_mut().find(|l| l.name == "Dense").expect("Dense");
        let mut mask = photocraft_doc::LayerMask::reveal_all();
        let shared = mask.surface.solid_tile(&[0.5]);
        let coords = (0..tiles).flat_map(|ty| (0..tiles).map(move |tx| TileCoord::new(tx, ty)));
        mask.surface.put_tiles(coords.map(|c| (c, shared.clone())));
        l.mask = Some(mask);
        Ok(())
    })
    .unwrap();
    let id = layer_id(&s, "Dense");
    let error = export_layer_channels_with(&s, &json!({"layer": id, "kind": "mask"}), |_, _| Ok(()))
        .expect_err("a mask past the dense budget is refused on native targets")
        .to_string();
    assert!(error.contains("working memory"), "{error}");
}

/// A Duotone document's inks are not applied to a mask export either.
#[test]
fn duotone_document_exports_the_mask_without_inks() {
    let mut s = session();
    s.execute("image.mode.grayscale", json!({})).unwrap();
    s.execute("image.mode.duotone", json!({"type": "duotone"})).unwrap();
    let grp = layer_id(&s, "Grp");
    let right = channel_pixel(&s, json!({"layer": grp, "kind": "mask"}), 15, 7);
    assert!((right[0] - 0.25).abs() < 0.02 && (right[0] - right[1]).abs() < 0.02, "mask is gray, not inked: {right:?}");
}

/// A document alpha channel or Quick Mask is not an extra sample of the isolated layer export:
/// a TIFF of the layer keeps its own transparency instead of being matted over white.
#[test]
fn document_channels_do_not_enter_the_layer_export() {
    let mut s = session();
    s.edit("channels", |doc, _| {
        fn find<'a>(layers: &'a mut [Layer], name: &str) -> Option<&'a mut Layer> {
            for l in layers {
                if l.name == name {
                    return Some(l);
                }
                if let Some(children) = l.children_mut()
                    && let Some(found) = find(children, name)
                {
                    return Some(found);
                }
            }
            None
        }
        let art = find(&mut doc.layers, "Art").expect("Art");
        let LayerContent::Raster(surface) = &mut art.content else { panic!("Art is a pixel layer") };
        // Half-transparent pixels so the layer's own transparency shows in the TIFF.
        let mut px = [0.0f32; 8];
        let k = photocraft_raster::from_rgba_into(&surface.format(), [0.0, 0.0, 1.0, 0.5], &mut px);
        surface.write_region(Rect::new(0, 0, 20, 15), &px[..k].repeat(20 * 15));
        Ok(())
    })
    .unwrap();
    s.execute("channel.new", json!({"fill": "white", "name": "Doc Alpha"})).unwrap();
    let art = layer_id(&s, "Art");
    let mut written = Vec::new();
    export_layer_channels_with(&s, &json!({"layer": art, "format": "tif"}), |_name, bytes| {
        written.push(bytes.to_vec());
        Ok(())
    })
    .unwrap();
    let img = photocraft_codecs::decode(&written[0]).unwrap();
    assert!(img.meta.extra_samples.is_empty(), "the document's alpha channel is not written as an extra sample");
    assert!(img.layout().has_alpha(), "the layer's own transparency is kept: {:?}", img.layout());
}
