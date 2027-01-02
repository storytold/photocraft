//! Smart objects and smart filters made in PhotoCraft survive a PSD save and open (#215): the
//! layer comes back as a live smart object (not pixels) with the same nested document (embedded
//! in `lnk2` as a PSB), transform, filter list and filter mask, and re-renders like before.
//!
//! Set `PHOTOCRAFT_SMART_PSD_OUT=<dir>` to keep the exported files (for opening in Photoshop).

use photocraft_doc::{Document, LayerContent, SmartObject, SmartSource};
use photocraft_engine::Session;
use photocraft_engine::smart_cmds::{decode_source, refresh_layer, source_bytes};
use photocraft_geom::Rect;
use serde_json::json;

const W: i32 = 96;
const H: i32 = 64;

pub(crate) fn session(depth: u64) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": W, "height": H, "depth": depth})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let r = Rect::new(8, 6, 80, 58);
        let mut data = Vec::new();
        for y in r.y0..r.y1 {
            for x in r.x0..r.x1 {
                let v = ((x * 7 + y * 13) % 23) as f32 / 22.0;
                data.extend(photocraft_raster::from_rgba(&fmt, [v, 1.0 - v, ((x * y) % 7) as f32 / 6.0, 1.0]));
            }
        }
        surf.write_region(r, &data);
        Ok(())
    })
    .unwrap();
    s
}

pub(crate) fn smart(doc: &Document) -> (u64, SmartObject) {
    doc.walk()
        .into_iter()
        .find_map(|(_, _, l)| match &l.content {
            LayerContent::Smart(sm) => Some((l.id.0, sm.clone())),
            _ => None,
        })
        .expect("a smart object")
}

fn max_diff(a: &[[f32; 4]], b: &[[f32; 4]]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).flat_map(|(p, q)| (0..4).map(move |c| (p[c] * p[3].max(0.0) - q[c] * q[3].max(0.0)).abs())).fold(0.0, f32::max)
}

/// Every block with inner structure re-parses strictly (`TaggedBlock::check_structure`).
fn structure_errors(bytes: &[u8]) -> Vec<String> {
    let f = craft_psd::PsdFile::from_bytes(bytes).unwrap();
    let mut errs = Vec::new();
    for b in &f.global_blocks {
        if let Err(e) = b.check_structure() {
            errs.push(format!("global {}: {e}", b.key_str()));
        }
    }
    for l in f.layers() {
        for b in &l.blocks {
            if let Err(e) = b.check_structure() {
                errs.push(format!("layer {}: {e}", b.key_str()));
            }
        }
    }
    errs
}

fn keep(name: &str, bytes: &[u8]) {
    if let Ok(dir) = std::env::var("PHOTOCRAFT_SMART_PSD_OUT") {
        std::fs::write(std::path::Path::new(&dir).join(name), bytes).unwrap();
    }
}

#[test]
fn rotated_text_and_shape_smart_object_survives_a_second_save() {
    for extension in ["psd", "psb"] {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": W, "height": H})).unwrap();
        s.execute("shape.create", json!({"kind": "rect", "rect": [8, 6, 45, 30], "fill": "#ae6325"})).unwrap();
        let shape = s.active().unwrap().active_layer.unwrap();
        s.execute("type.create", json!({"text": "Hi", "size": 16, "x": 12, "y": 25})).unwrap();
        s.execute("layer.select", json!({"layer": shape.0, "mode": "add"})).unwrap();
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        s.execute("edit.transform", json!({"matrix": [1, 0, 0, 1, 12, 8]})).unwrap();
        let name = format!("smart.{extension}");
        let reopen = |doc: &Document| {
            let bytes = photocraft_io::export(doc, extension, &Default::default()).unwrap().bytes;
            photocraft_io::import(&name, &bytes).unwrap().document
        };
        let back = reopen(&s.active().unwrap().doc);
        let (id, before) = smart(&back);
        let mut s = Session::new();
        s.add_document(back, None);
        s.execute("layer.select", json!({"layer": id})).unwrap();
        let rect = before.cache.as_ref().unwrap().content_bounds();
        let [x0, y0, x1, y1] = [rect.x0, rect.y0, rect.x1, rect.y1].map(f64::from);
        let (sin, cos) = 0.31_f64.sin_cos();
        let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        let quad = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| [cx + cos * (x - cx) - sin * (y - cy), cy + sin * (x - cx) + cos * (y - cy)]);
        s.execute("edit.transform", json!({"layer": id, "rect": [x0, y0, x1, y1], "quad": quad})).unwrap();
        let doc = &s.active().unwrap().doc;
        let (_, rotated) = smart(doc);
        assert!((rotated.transform.m[1] - sin).abs() < 1e-9, "{extension}: rotation committed");
        assert_ne!(rotated.transform, before.transform);
        let back = reopen(doc);
        let (_, saved) = smart(&back);
        assert!(saved.perspective.is_none(), "{extension}: the rotation stays affine");
        for (a, b) in saved.transform.m.iter().zip(rotated.transform.m) {
            assert!((a - b).abs() < 1e-9, "{extension}: saved {:?}, committed {:?}", saved.transform, rotated.transform);
        }
        assert!(max_diff(&photocraft_compose::flatten(&back).px, &photocraft_compose::flatten(doc).px) <= 1.0 / 255.0 + 1e-6);
    }
}

#[test]
fn smart_objects_and_filters_survive_psd() {
    for depth in [8, 16, 32] {
        let mut s = session(depth);
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        s.execute("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 40, "height": 64})).unwrap();
        s.execute("filter.noise.addNoise", json!({"amount": 20, "seed": 3, "distribution": "gaussian"})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        // RGB 32-bit documents refuse Screen (#26619).
        let blend = if depth == 32 { "multiply" } else { "screen" };
        s.execute("layer.smartFilter.blendingOptions", json!({"opacity": 0.5, "blend": blend})).unwrap();
        s.execute("filter.stylize.emboss", json!({"angle": 120, "height": 2, "amount": 80})).unwrap();
        s.execute("layer.smartFilter.setVisible", json!({"index": 2, "visible": false})).unwrap();
        let id = s.active().unwrap().active_layer.unwrap().0;
        s.execute("edit.transform", json!({"layer": id, "matrix": [0.75, 0, 0, 0.75, 10, 4]})).unwrap();
        let doc = s.active().unwrap().doc.clone();
        let (_, before) = smart(&doc);
        let SmartSource::Embedded { bytes: pcraft, .. } = &before.source else { panic!("embedded") };
        let nested = decode_source("x.pcraft", pcraft).unwrap();

        let out = photocraft_io::export(&doc, "psd", &Default::default()).unwrap();
        assert!(!out.warnings.iter().any(|w| w.contains("pixels")), "{:?}", out.warnings);
        assert_eq!(structure_errors(&out.bytes), Vec::<String>::new());
        keep(&format!("smart-{depth}.psd"), &out.bytes);

        let back = photocraft_io::import("x.psd", &out.bytes).unwrap().document;
        let (bid, after) = smart(&back);
        assert!(matches!(after.source, SmartSource::Linked { .. }), "depth {depth}: source in lnk2");
        // Same filters, blending and settings (numbers may come back as floats, defaults spelled out).
        assert_eq!(after.smart_filters.len(), before.smart_filters.len());
        for (a, b) in after.smart_filters.iter().zip(&before.smart_filters) {
            assert_eq!((&a.command, a.blend, a.opacity, a.visible), (&b.command, b.blend, b.opacity, b.visible), "depth {depth}");
            for (k, v) in b.params.as_object().unwrap() {
                let w = &a.params[k];
                assert!(w == v || w.as_f64().zip(v.as_f64()).is_some_and(|(x, y)| x == y), "{}: {k} {v} came back as {w}", b.command);
            }
        }
        assert_eq!(after.filters_enabled, before.filters_enabled);
        assert_eq!(before.drawn_interpolation, Some(photocraft_geom::Interpolation::BicubicAutomatic), "the default preference");
        assert_eq!(after.drawn_interpolation, before.drawn_interpolation, "depth {depth}: drawing method");
        // The filter mask covers the same pixels (PSD extends it with white past its bounds).
        let (ma, mb) = (after.filter_mask.as_ref().unwrap(), before.filter_mask.as_ref().unwrap());
        assert_eq!((ma.enabled, ma.linked), (mb.enabled, mb.linked));
        let area = doc.bounds().union(&before.cache.as_ref().unwrap().content_bounds());
        let (mut va, mut vb) = (Vec::new(), Vec::new());
        ma.values_into(area, &mut va);
        mb.values_into(area, &mut vb);
        assert_eq!(va, vb, "depth {depth}: filter mask");
        for (a, b) in after.transform.m.iter().zip(before.transform.m) {
            assert!((a - b).abs() < 1e-9, "depth {depth}: transform {:?} vs {:?}", after.transform, before.transform);
        }
        // The nested document came back (as the embedded PSB), layer for layer.
        let (name, src) = source_bytes(&back.metadata, &after.source).unwrap();
        assert!(name.ends_with(".psb"), "{name}");
        let inner = decode_source(&name, &src).unwrap();
        assert_eq!((inner.size, inner.layers.len(), inner.depth), (nested.size, nested.layers.len(), nested.depth));
        assert!(max_diff(&photocraft_compose::flatten(&inner).px, &photocraft_compose::flatten(&nested).px) <= 1.0 / 255.0 + 1e-6);
        // And it re-renders from that source like the original did.
        let mut l = back.layer(photocraft_doc::LayerId(bid)).unwrap().clone();
        assert!(refresh_layer(&back, &mut l).unwrap());
        let mut rerendered = back.clone();
        *rerendered.layer_mut(photocraft_doc::LayerId(bid)).unwrap() = l;
        let d = max_diff(&photocraft_compose::flatten(&rerendered).px, &photocraft_compose::flatten(&doc).px);
        assert!(d <= 2.0 / 255.0, "depth {depth}: re-render differs by {d}");

        // Saving the re-imported file again keeps the same embedded file (no growth).
        let again = photocraft_io::export(&back, "psd", &Default::default()).unwrap();
        assert_eq!(structure_errors(&again.bytes), Vec::<String>::new());
        assert!(again.bytes.len() <= out.bytes.len() + 64, "{} vs {}", again.bytes.len(), out.bytes.len());
    }
}

#[test]
fn camera_raw_psd_filters_survive_re_editing_native_save_and_undo() {
    for depth in [8, 16, 32] {
        let mut s = session(depth);
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        s.execute("filter.blur.gaussianBlur", json!({"radius": 1})).unwrap();
        s.execute("select.rect", json!({"x": 10, "y": 8, "width": 50, "height": 40})).unwrap();
        s.execute(
            "filter.cameraRaw",
            json!({
                "exposure": 1.15, "contrast": -38, "highlights": 35, "shadows": -50, "whites": 49, "blacks": -34,
                "curveDarks": -21, "curveLights": 38, "hslHue": [-50, 0, 29, 1, 0, 0, 0, 0],
                "temperature": -26, "tint": -25, "texture": -31, "clarity": 30, "dehaze": -34, "vibrance": 33, "saturation": 33,
                "sharpenAmount": 43, "sharpenRadius": 1.2, "sharpenDetail": 36, "sharpenMasking": 30,
                "noiseLuminance": 47, "noiseLuminanceDetail": 50, "noiseColor": 25, "noiseColorDetail": 50,
                "gradeShadows": {"hue": 117, "sat": 52, "lum": -24}, "gradeMidtones": {"hue": 51, "sat": 51, "lum": 41},
                "gradeHighlights": {"hue": 316, "sat": 70, "lum": 28}, "gradeGlobal": {"hue": 20, "sat": 61, "lum": 45},
                "gradeBlending": 36, "gradeBalance": 35, "grainAmount": 45, "grainSize": 25, "grainRoughness": 50,
                "pointCurve": [[0, 0], [146, 102], [255, 255]], "pointCurveRed": [[0, 0], [90, 174], [255, 255]],
                "pointCurveGreen": [[0, 0], [162, 122], [255, 255]], "pointCurveBlue": [[0, 0], [129, 202], [255, 255]]
            }),
        )
        .unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        s.execute("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
        let before = s.active().unwrap().doc.clone();
        let out = photocraft_io::export(&before, "psd", &Default::default()).unwrap();
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
        assert!(structure_errors(&out.bytes).is_empty());
        let back = photocraft_io::import("camera-raw.psd", &out.bytes).unwrap().document;
        let (layer, imported) = smart(&back);
        let (_, original) = smart(&before);
        let mask_values = |sm: &SmartObject| {
            let mut values = Vec::new();
            sm.filter_mask.as_ref().unwrap().values_into(before.bounds(), &mut values);
            values
        };
        assert_eq!(imported.smart_filters.len(), 3);
        assert_eq!(imported.smart_filters[1].command, "filter.cameraRaw");
        assert_eq!(mask_values(&imported), mask_values(&original));
        let expected = photocraft_engine::lens_cmds::raw_params("filter.cameraRaw", &original.smart_filters[1].params).unwrap();
        let actual = photocraft_engine::lens_cmds::raw_params("filter.cameraRaw", &imported.smart_filters[1].params).unwrap();
        assert_eq!(actual, expected, "{depth}-bit");
        let template = imported.smart_filters[1].params["__cameraRawPsd"].clone();
        let mut edited = Session::new();
        edited.add_document(back, None);
        edited.execute("layer.smartFilter.setParams", json!({"layer": layer, "index": 1, "params": {"exposure": 0, "curveLights": 0}})).unwrap();
        assert_eq!(smart(&edited.active().unwrap().doc).1.smart_filters[1].params["__cameraRawPsd"], template);
        let changed = edited.active().unwrap().doc.clone();
        edited.undo();
        assert_eq!(smart(&edited.active().unwrap().doc).1.smart_filters[1].params["exposure"], imported.smart_filters[1].params["exposure"]);
        edited.redo();
        assert_eq!(*edited.active().unwrap().doc, *changed);
        let native = photocraft_format::save_to_bytes(&changed, &Default::default()).unwrap();
        let native_back = photocraft_format::load_from_bytes(&native).unwrap();
        assert_eq!(smart(&native_back).1.smart_filters, smart(&changed).1.smart_filters);
        let out = photocraft_io::export(&native_back, "psd", &Default::default()).unwrap();
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
        assert!(structure_errors(&out.bytes).is_empty());
        let back = photocraft_io::import("edited.psd", &out.bytes).unwrap().document;
        let (_, after) = smart(&back);
        assert_eq!(after.smart_filters.len(), 3);
        let params = photocraft_engine::lens_cmds::raw_params("filter.cameraRaw", &after.smart_filters[1].params).unwrap();
        assert_eq!((params.exposure, params.curve_lights), (0.0, 0.0));
        assert_eq!(params.hsl_hue, expected.hsl_hue);
        assert_eq!(mask_values(&after), mask_values(&original));
        let mut unfiltered = after.clone();
        unfiltered.smart_filters.clear();
        assert!(photocraft_engine::smart_cmds::render(&back, &unfiltered).unwrap().is_some());
    }
}

/// Private, user-supplied files remain outside the repository. Set PHOTOCRAFT_CAMERA_RAW_PSD
/// to check a Camera Raw fixture and PHOTOCRAFT_SMART_PSD_OUT to retain exports for manual checks.
#[test]
#[ignore = "requires a user-supplied Camera Raw PSD"]
fn camera_raw_psd_fixture() {
    let path = std::env::var("PHOTOCRAFT_CAMERA_RAW_PSD").expect("set PHOTOCRAFT_CAMERA_RAW_PSD");
    let bytes = std::fs::read(&path).unwrap();
    let imported = photocraft_io::import("fixture.psd", &bytes).unwrap();
    let (_, sm) = smart(&imported.document);
    let index = sm
        .smart_filters
        .iter()
        .position(|f| {
            photocraft_io::smart_map::item_for_filter(f)
                .ok()
                .is_some_and(|item| matches!(item.get("Fltr"), Some(craft_psd::descriptor::Value::Descriptor(d)) if d.class_id.is("Adobe Camera Raw Filter")))
        })
        .expect("a Camera Raw filter");
    let original_item = photocraft_io::smart_map::item_for_filter(&sm.smart_filters[index]).unwrap();
    let out = photocraft_io::export(&imported.document, "psd", &Default::default()).unwrap();
    assert!(!out.warnings.iter().any(|w| w.contains("smart filter")), "{:?}", out.warnings);
    assert!(structure_errors(&out.bytes).is_empty());
    keep("camera-raw-roundtrip.psd", &out.bytes);
    let back = photocraft_io::import("roundtrip.psd", &out.bytes).unwrap().document;
    let (layer, _) = smart(&back);
    assert_eq!(photocraft_io::smart_map::item_for_filter(&smart(&back).1.smart_filters[index]).unwrap(), original_item);
    let native = photocraft_format::save_to_bytes(&back, &Default::default()).unwrap();
    assert_eq!(smart(&photocraft_format::load_from_bytes(&native).unwrap()).1.smart_filters, smart(&back).1.smart_filters);
    if sm.smart_filters[index].command == photocraft_io::smart_map::UNSUPPORTED_FILTER {
        assert_eq!(smart(&back).1.smart_filters[index].command, photocraft_io::smart_map::UNSUPPORTED_FILTER);
        println!("Camera Raw settings survive PSD and native saves; active unmapped controls keep this filter opaque");
        return;
    }
    let mut s = Session::new();
    s.add_document(back, None);
    s.execute("layer.smartFilter.setParams", json!({"layer": layer, "index": index, "params": {"exposure": 0.5}})).unwrap();
    let out = photocraft_io::export(&s.active().unwrap().doc, "psd", &Default::default()).unwrap();
    assert!(!out.warnings.iter().any(|w| w.contains("smart filter")), "{:?}", out.warnings);
    assert!(structure_errors(&out.bytes).is_empty());
    keep("camera-raw-edited.psd", &out.bytes);
    let back = photocraft_io::import("edited.psd", &out.bytes).unwrap().document;
    let after = &smart(&back).1.smart_filters[index];
    assert_eq!(after.params["exposure"], 0.5);
    let mut expected = original_item;
    let mut fltr = match expected.get("Fltr").unwrap() {
        craft_psd::descriptor::Value::Descriptor(d) => d.clone(),
        _ => panic!("Fltr must be a descriptor"),
    };
    fltr.items.iter_mut().find(|(key, _)| key.is("Ex12")).unwrap().1 = craft_psd::descriptor::Value::Double(0.5);
    expected.items.iter_mut().find(|(key, _)| key.is("Fltr")).unwrap().1 = craft_psd::descriptor::Value::Descriptor(fltr);
    assert_eq!(photocraft_io::smart_map::item_for_filter(after).unwrap(), expected, "only Exposure changes");
}

/// Every colour model: the smart object, its filters and the filter cache's unfiltered pixels
/// (in the document's model, CMYK inverted and 16-bit Lab scaled as in layer channels) survive.
#[test]
fn smart_filters_survive_psd_in_every_colour_model() {
    for (mode, depth) in [("cmyk", 8), ("cmyk", 16), ("grayscale", 8), ("lab", 8), ("lab", 16)] {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 32, "height": 24, "mode": mode, "depth": depth})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        s.execute("select.rect", json!({"x": 4, "y": 4, "width": 20, "height": 12})).unwrap();
        s.execute("edit.fill", json!({"color": "#c83c28"})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        s.execute("filter.blur.gaussianBlur", json!({"radius": 1.5})).unwrap();
        let doc = s.active().unwrap().doc.clone();
        let out = photocraft_io::export(&doc, "psd", &Default::default()).unwrap();
        assert!(!out.warnings.iter().any(|w| w.contains("smart")), "{mode} {depth}: {:?}", out.warnings);
        assert_eq!(structure_errors(&out.bytes), Vec::<String>::new());
        let back = photocraft_io::import("x.psd", &out.bytes).unwrap().document;
        let ((_, a), (_, b)) = (smart(&doc), smart(&back));
        assert_eq!(b.smart_filters.len(), 1, "{mode} {depth}");
        assert_eq!(b.smart_filters[0].command, a.smart_filters[0].command);
        // The cache's unfiltered planes decode back to the unfiltered rendering.
        let f = craft_psd::PsdFile::from_bytes(&out.bytes).unwrap();
        let fx = f.global_blocks.iter().find(|g| &g.key == b"FEid").map(|g| craft_psd::filter_effects::FilterEffects::parse(&g.data).unwrap()).unwrap();
        let item = &fx.items[0];
        let (w, h) = item.rect.size().unwrap();
        let bits = u16::try_from(item.depth).unwrap();
        let first = item.slots[0].as_ref().unwrap().decode(w, h, bits).unwrap();
        let mut unfiltered = a.clone();
        unfiltered.smart_filters.clear();
        let px = photocraft_engine::smart_cmds::render(&doc, &unfiltered).unwrap().unwrap();
        let (x, y) = (10 - item.rect.left, 8 - item.rect.top);
        let at = (y as usize * w + x as usize) * usize::from(bits / 8);
        let stored = if bits == 8 { f32::from(first[at]) / 255.0 } else { f32::from(u16::from_be_bytes([first[at], first[at + 1]])) / 65535.0 };
        let v = px.sample_channel(10, 8, 0);
        let expect = if mode == "cmyk" { 1.0 - v } else { v };
        assert!((stored - expect).abs() < 0.01, "{mode} {depth}: slot 0 holds {stored}, expected {expect}");
    }
}

/// Writes sample files for checking in Photoshop (`PHOTOCRAFT_SMART_PSD_OUT`): per depth, a
/// plain layer, a smart object without filters, and one with filters.
#[test]
#[ignore = "writes files for a manual Photoshop check"]
fn photoshop_samples() {
    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("rgb", 32), ("cmyk", 8), ("lab", 16), ("grayscale", 8)] {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": W, "height": H, "mode": mode, "depth": depth})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        s.execute("select.rect", json!({"x": 10, "y": 8, "width": 50, "height": 40})).unwrap();
        s.execute("edit.fill", json!({"color": "#c83c28"})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        let tag = format!("{mode}{depth}");
        keep(&format!("plain-{tag}.psd"), &photocraft_io::export(&s.active().unwrap().doc, "psd", &Default::default()).unwrap().bytes);
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        keep(&format!("nofilter-{tag}.psd"), &photocraft_io::export(&s.active().unwrap().doc, "psd", &Default::default()).unwrap().bytes);
        s.execute("filter.blur.gaussianBlur", json!({"radius": 3})).unwrap();
        keep(&format!("gauss-{tag}.psd"), &photocraft_io::export(&s.active().unwrap().doc, "psd", &Default::default()).unwrap().bytes);
    }
}

/// PSD export of a 24 MP smart object versus the same layer as pixels (release:
/// `cargo test --release -p photocraft-engine --test it -- --ignored --nocapture smart_psd::perf`).
#[test]
#[ignore = "benchmark"]
fn perf_24mp_smart_object_export() {
    let (w, h) = (6000, 4000);
    let mut s = Session::new();
    s.execute("file.new", json!({"width": w, "height": h, "depth": 8})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let r = Rect::new(0, 0, w, h);
        let mut data = Vec::with_capacity((w * h * 4) as usize);
        for y in r.y0..r.y1 {
            for x in r.x0..r.x1 {
                // Photo-like: smooth gradients plus a little texture (RLE can't collapse it).
                let v = (x as f32 / w as f32) * 0.7 + (((x * 31 + y * 17) % 29) as f32 / 29.0) * 0.1;
                data.extend(photocraft_raster::from_rgba(&fmt, [v, (y as f32 / h as f32) * 0.8, 1.0 - v, 1.0]));
            }
        }
        surf.write_region(r, &data);
        Ok(())
    })
    .unwrap();
    let time = |doc: &Document| {
        let t = std::time::Instant::now();
        let out = photocraft_io::export(doc, "psd", &Default::default()).unwrap();
        (t.elapsed().as_secs_f64(), out.bytes.len(), out.warnings)
    };
    let (tf, sf, _) = time(&s.active().unwrap().doc);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let (ts, ss, ws) = time(&s.active().unwrap().doc);
    assert!(ws.is_empty(), "{ws:?}");
    s.execute("filter.blur.gaussianBlur", json!({"radius": 3})).unwrap();
    let (tg, sg, wg) = time(&s.active().unwrap().doc);
    assert!(wg.is_empty(), "{wg:?}");
    let mb = |b: usize| b as f64 / 1e6;
    eprintln!(
        "24 MP PSD export: pixels {tf:.2} s {:.1} MB | smart object {ts:.2} s {:.1} MB | + Gaussian Blur smart filter {tg:.2} s {:.1} MB",
        mb(sf),
        mb(ss),
        mb(sg)
    );
    // The embedded file is about one more copy of the layer; the filter cache one more again.
    assert!(ss < sf * 5 / 2, "smart object {ss} vs pixels {sf}");
    assert!(sg < sf * 4, "with filters {sg} vs pixels {sf}");
}

#[test]
fn edited_psd_smart_objects_drop_their_old_file() {
    let mut s = session(8);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let doc = s.active().unwrap().doc.clone();
    let first = photocraft_io::export(&doc, "psd", &Default::default()).unwrap().bytes;
    // Re-open, edit the contents (a new embedded file), save: one embedded file, the new one.
    let mut s2 = Session::new();
    s2.add_document(photocraft_io::import("a.psd", &first).unwrap().document, None);
    let (id, _) = smart(&s2.active().unwrap().doc);
    s2.select_layer(photocraft_doc::LayerId(id)).unwrap();
    s2.execute("layer.smartObjects.editContents", json!({})).unwrap();
    s2.execute("image.adjustments.invert", json!({})).unwrap();
    s2.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    let parent = s2.documents().iter().position(|d| d.doc.layer(photocraft_doc::LayerId(id)).is_some()).unwrap();
    let doc2 = s2.documents()[parent].doc.clone();
    let second = photocraft_io::export(&doc2, "psd", &Default::default()).unwrap().bytes;
    let f = craft_psd::PsdFile::from_bytes(&second).unwrap();
    let uuids: Vec<String> = f.global_blocks.iter().filter(|b| &b.key == b"lnk2").flat_map(|b| photocraft_io::linked::block_uuids(&b.data)).collect();
    let back = photocraft_io::import("b.psd", &second).unwrap().document;
    let (_, sm) = smart(&back);
    let SmartSource::Linked { path } = &sm.source else { panic!() };
    assert_eq!(uuids, vec![path.clone()]);
}

/// A Displace smart filter from a Photoshop mockup PSD carries its displacement map embedded
/// (`DspD`, stretched over the canvas): it re-renders displaced instead of passing the pixels
/// through, and keeps that map through PSD export, `.pcraft` and a PSD re-import.
#[test]
fn displace_psd_filter_renders_with_its_embedded_map() {
    use craft_psd::descriptor::{Descriptor, Id, UnicodeString, Value};
    for depth in [8, 16, 32] {
        let mut s = session(depth);
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        let id = photocraft_doc::LayerId(s.active().unwrap().active_layer.unwrap().0);
        // Photoshop's layout: height, width, mode 3, horizontal plane (all right), vertical plane
        // (neutral), padding. 128/255 is a hair over mid-grey: a sub-pixel vertical shift.
        let (mw, mh) = (12u32, 8u32);
        let n = (mw * mh) as usize;
        let mut tdta = [mh.to_le_bytes().as_slice(), &mw.to_le_bytes(), &3u16.to_le_bytes()].concat();
        tdta.extend(std::iter::repeat_n(255, n).chain(std::iter::repeat_n(128, n)).chain(std::iter::repeat_n(0, mw as usize)));
        let e = |t: &str, v: &str| Value::Enumerated { type_id: Id::new(t), value: Id::new(v) };
        let fltr = Descriptor::new("Dspl")
            .with("HrzS", Value::Integer(10))
            .with("VrtS", Value::Integer(10))
            .with("DspM", e("DspM", "StrF"))
            .with("UndA", e("UndA", "RptE"))
            .with("DspF", Value::Alias(b"Macintosh HD:displace.psd".to_vec()))
            .with("EmbF", Value::Boolean(true))
            .with("DspD", Value::RawData(tdta));
        let item = Descriptor::new("filterFX")
            .with("Nm  ", Value::Text(UnicodeString::new_nul("Displace...")))
            .with("enab", Value::Boolean(true))
            .with("hasoptions", Value::Boolean(true))
            .with("Fltr", Value::Descriptor(fltr))
            .with("filterID", Value::Integer(1148416108));
        let filter = photocraft_io::smart_map::filter_from_item(&item);
        assert_eq!(filter.command, "filter.distort.displace");
        s.edit("displace", |doc, _| {
            let mut l = doc.layer(id).unwrap().clone();
            let LayerContent::Smart(sm) = &mut l.content else { panic!("smart") };
            sm.smart_filters.push(filter.clone());
            assert!(refresh_layer(doc, &mut l).unwrap());
            *doc.layer_mut(id).unwrap() = l;
            Ok(())
        })
        .unwrap();
        let doc = s.active().unwrap().doc.clone();
        let alpha = |doc: &Document, x: i32| smart(doc).1.cache.unwrap().pixel(x, 30)[3];
        // 10 % of 128 px at full map contrast: the content (x 8..80) is read from 12.8 px to the
        // right, so it moves left over the canvas edge and leaves its right edge.
        assert!(alpha(&doc, 2) > 0.99 && alpha(&doc, 75) < 0.01, "depth {depth}: {} {}", alpha(&doc, 2), alpha(&doc, 75));

        let out = photocraft_io::export(&doc, "psd", &Default::default()).unwrap();
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
        assert_eq!(structure_errors(&out.bytes), Vec::<String>::new());
        let back = photocraft_io::import("displace.psd", &out.bytes).unwrap().document;
        let native = photocraft_format::load_from_bytes(&photocraft_format::save_to_bytes(&back, &Default::default()).unwrap()).unwrap();
        for doc in [&back, &native] {
            let (bid, after) = smart(doc);
            assert_eq!(after.smart_filters, vec![filter.clone()], "depth {depth}");
            let mut l = doc.layer(photocraft_doc::LayerId(bid)).unwrap().clone();
            assert!(refresh_layer(doc, &mut l).unwrap());
            let LayerContent::Smart(sm) = &l.content else { panic!("smart") };
            let (a, b) = (sm.cache.as_ref().unwrap(), smart(&s.active().unwrap().doc).1.cache.unwrap());
            assert_eq!((a.pixel(2, 30)[3], a.pixel(75, 30)[3]), (b.pixel(2, 30)[3], b.pixel(75, 30)[3]), "depth {depth}: re-render");
        }
    }
}

/// #9162: a Photoshop Displace smart filter that names its map file (`DspF`, a `Pth `) without
/// embedding it was skipped as "not supported" on Replace Contents. Opened from PSD, it now reads
/// that file and the replaced contents come out displaced.
#[test]
fn displace_psd_filter_with_only_a_map_path_renders_after_replace_contents() {
    use craft_psd::descriptor::{Descriptor, Id, UnicodeString, Value};
    let dir = std::env::temp_dir().join(format!("pcraft-9162-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let png = |name: &str, size: (u32, u32), c: [f32; 4]| {
        let d = Document::with_background(
            "m",
            photocraft_geom::Size::new(size.0, size.1),
            photocraft_color::ColorMode::Rgb,
            photocraft_color::SampleType::U8,
            photocraft_color::Color::rgba(c[0], c[1], c[2], c[3]),
        );
        let path = dir.join(name);
        std::fs::write(&path, photocraft_io::export(&d, "png", &Default::default()).unwrap().bytes).unwrap();
        path.to_str().unwrap().to_string()
    };
    // Red is the horizontal map (full right), green the vertical one (about neutral), as in the
    // issue's map.
    let map = png("map.png", (12, 8), [1.0, 0.5, 0.5, 1.0]);
    let design = png("design.png", (72, 52), [1.0, 0.0, 0.0, 1.0]);
    // `DspF` as Photoshop writes a path: `txtu`, sizes (LE), UTF-16LE with a trailing NUL.
    let units: Vec<u16> = map.encode_utf16().chain([0]).collect();
    let mut pth = b"txtu".to_vec();
    pth.extend((12 + 2 * units.len() as u32).to_le_bytes());
    pth.extend((units.len() as u32).to_le_bytes());
    pth.extend(units.iter().flat_map(|u| u.to_le_bytes()));
    let e = |t: &str, v: &str| Value::Enumerated { type_id: Id::new(t), value: Id::new(v) };
    let fltr = Descriptor::new("Dspl")
        .with("HrzS", Value::Integer(10))
        .with("VrtS", Value::Integer(10))
        .with("DspM", e("DspM", "StrF"))
        .with("UndA", e("UndA", "RptE"))
        .with("DspF", Value::Path(pth));
    let item = Descriptor::new("filterFX")
        .with("Nm  ", Value::Text(UnicodeString::new_nul("Displace...")))
        .with("enab", Value::Boolean(true))
        .with("hasoptions", Value::Boolean(true))
        .with("Fltr", Value::Descriptor(fltr))
        .with("filterID", Value::Integer(1148416108));
    for depth in [8, 16, 32] {
        let mut s = session(depth);
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        let id = photocraft_doc::LayerId(s.active().unwrap().active_layer.unwrap().0);
        s.edit("displace", |doc, _| {
            let LayerContent::Smart(sm) = &mut doc.layer_mut(id).unwrap().content else { panic!("smart") };
            sm.smart_filters.push(photocraft_io::smart_map::filter_from_item(&item));
            Ok(())
        })
        .unwrap();
        let psd = photocraft_io::export(&s.active().unwrap().doc, "psd", &Default::default()).unwrap().bytes;
        // The issue's flow: open the PSD, Replace Contents of the smart object.
        let mut s2 = Session::new();
        s2.add_document(photocraft_io::import("pc-displace-repro.psd", &psd).unwrap().document, None);
        let (sid, _) = smart(&s2.active().unwrap().doc);
        let out = s2.execute("layer.smartObjects.replaceContents", json!({"layer": sid, "path": design})).unwrap();
        assert_eq!(out["warnings"], json!([]), "depth {depth}");
        let cache = smart(&s2.active().unwrap().doc).1.cache.unwrap();
        // 10 % of 128 px at full map contrast: the design (x 8..80) moves 12.8 px left.
        let alpha = |x: i32| cache.pixel(x, 30)[3];
        assert!(alpha(2) > 0.99 && alpha(75) < 0.01, "depth {depth}: {} {}", alpha(2), alpha(75));
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// A Perspective Warp smart filter as Photoshop writes it (`perspectiveWarpTransform`: vertices,
/// warped vertices and quads of vertex indices, document pixels) opens as
/// `layer.smartObjects.perspectiveWarp` and re-renders warped instead of flat (#6268), and keeps
/// its planes through PSD export, `.pcraft` and a PSD re-import.
#[test]
fn perspective_warp_psd_filter_renders_warped() {
    use craft_psd::descriptor::{Descriptor, UnicodeString, Value};
    let pnts = |p: &[[f64; 2]]| {
        let px = |v: f64| Value::UnitFloat { unit: *b"#Pxl", value: v };
        Value::List(p.iter().map(|q| Value::Descriptor(Descriptor::new("Pnt ").with("Hrzn", px(q[0])).with("Vrtc", px(q[1])))).collect())
    };
    let quad = Descriptor::new("perspectiveWarpQuad").with("indices", Value::List((0..4).map(Value::Integer).collect()));
    let fltr = Descriptor::new("perspectiveWarpTransform")
        .with("vertices", pnts(&[[8.0, 6.0], [80.0, 6.0], [80.0, 58.0], [8.0, 58.0]]))
        // The right edge moves in and shrinks: the content no longer reaches x = 70.
        .with("warpedVertices", pnts(&[[8.0, 6.0], [50.0, 20.0], [50.0, 44.0], [8.0, 58.0]]))
        .with("quads", Value::List(vec![Value::Descriptor(quad)]));
    let item = Descriptor::new("filterFX")
        .with("Nm  ", Value::Text(UnicodeString::new_nul("Perspective Warp...")))
        .with("enab", Value::Boolean(true))
        .with("hasoptions", Value::Boolean(true))
        .with("Fltr", Value::Descriptor(fltr))
        .with("filterID", Value::Integer(708));
    for depth in [8, 16, 32] {
        let mut s = session(depth);
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        let id = photocraft_doc::LayerId(s.active().unwrap().active_layer.unwrap().0);
        let filter = photocraft_io::smart_map::filter_from_item(&item);
        assert_eq!(filter.command, "layer.smartObjects.perspectiveWarp");
        s.edit("perspective warp", |doc, _| {
            let mut l = doc.layer(id).unwrap().clone();
            let LayerContent::Smart(sm) = &mut l.content else { panic!("smart") };
            sm.smart_filters.push(filter.clone());
            assert!(refresh_layer(doc, &mut l).unwrap());
            *doc.layer_mut(id).unwrap() = l;
            Ok(())
        })
        .unwrap();
        let doc = s.active().unwrap().doc.clone();
        let alpha = |doc: &Document, x: i32, y: i32| smart(doc).1.cache.unwrap().pixel(x, y)[3];
        assert!(alpha(&doc, 20, 30) > 0.99 && alpha(&doc, 70, 30) < 0.01 && alpha(&doc, 45, 10) < 0.01, "depth {depth}: warped");

        let out = photocraft_io::export(&doc, "psd", &Default::default()).unwrap();
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
        assert_eq!(structure_errors(&out.bytes), Vec::<String>::new());
        keep(&format!("perspective-warp-{depth}.psd"), &out.bytes);
        let back = photocraft_io::import("perspective.psd", &out.bytes).unwrap().document;
        let native = photocraft_format::load_from_bytes(&photocraft_format::save_to_bytes(&back, &Default::default()).unwrap()).unwrap();
        for doc in [&back, &native] {
            let (bid, after) = smart(doc);
            assert_eq!(after.smart_filters, vec![filter.clone()], "depth {depth}");
            let mut l = doc.layer(photocraft_doc::LayerId(bid)).unwrap().clone();
            assert!(refresh_layer(doc, &mut l).unwrap());
            let LayerContent::Smart(sm) = &l.content else { panic!("smart") };
            let (a, b) = (sm.cache.as_ref().unwrap(), smart(&s.active().unwrap().doc).1.cache.unwrap());
            assert_eq!(a.pixel(20, 30), b.pixel(20, 30), "depth {depth}: re-render");
            assert_eq!(a.pixel(70, 30), b.pixel(70, 30), "depth {depth}: re-render");
        }
    }
}

/// A version-2 `liFD` item, as in Photoshop CS2's `lnkD` block: the fields every version has, and
/// none of the version 5–7 fields after the file data.
fn lifd_v2(f: &photocraft_io::linked::LinkedFile) -> Vec<u8> {
    let mut item = b"liFD".to_vec();
    item.extend_from_slice(&2u32.to_be_bytes());
    item.push(f.uuid.len() as u8);
    item.extend_from_slice(f.uuid.as_bytes());
    let name: Vec<u16> = f.file_name.encode_utf16().collect();
    item.extend_from_slice(&(name.len() as u32).to_be_bytes());
    item.extend(name.iter().flat_map(|u| u.to_be_bytes()));
    item.extend_from_slice(&photocraft_io::linked::file_type(&f.bytes));
    item.extend_from_slice(b"8BIM");
    item.extend_from_slice(&(f.bytes.len() as u64).to_be_bytes());
    item.push(0); // no open-file descriptor
    item.extend_from_slice(&f.bytes);
    let mut out = (item.len() as u64).to_be_bytes().to_vec();
    out.extend(item);
    out.resize(out.len().next_multiple_of(4), 0);
    out
}

/// `doc` saved as PSD, then rewritten into Photoshop CS2's layout: no `SoLd`, and `lnkD` with
/// version-2 items.
fn cs2_layout(doc: &Document) -> Vec<u8> {
    let out = photocraft_io::export(doc, "psd", &Default::default()).unwrap();
    let mut file = craft_psd::PsdFile::from_bytes(&out.bytes).unwrap();
    for rec in file.layers_mut() {
        rec.blocks.retain(|b| !matches!(&b.key, b"SoLd" | b"SoLE"));
    }
    assert!(file.layers().iter().any(|l| l.block(b"PlLd").is_some()));
    let links = file.global_blocks.iter_mut().find(|b| &b.key == b"lnk2").unwrap();
    let files = photocraft_io::linked::parse_linked_files(&links.data);
    assert_eq!(files.len(), 1);
    links.key = *b"lnkD";
    links.data = files.iter().flat_map(lifd_v2).collect();
    file.to_bytes().unwrap()
}

/// Photoshop CS2 predates `SoLd`: its placed layers carry a `PlLd` block alone, and the embedded
/// file sits in a global `lnkD` block of older `liFD` items. Such a smart object's contents open
/// (they were "unavailable") and it re-renders in place from them (#2465).
#[test]
fn cs2_plld_only_smart_object_opens_its_contents() {
    let mut s = session(8);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap().0;
    s.execute("edit.transform", json!({"layer": id, "matrix": [0.75, 0, 0, 0.75, 10, 4]})).unwrap();
    let doc = s.active().unwrap().doc.clone();
    let (_, before) = smart(&doc);
    let SmartSource::Embedded { bytes: pcraft, .. } = &before.source else { panic!("embedded") };
    let nested = decode_source("x.pcraft", pcraft).unwrap();

    let back = photocraft_io::import("cs2.psd", &cs2_layout(&doc)).unwrap().document;
    let (bid, after) = smart(&back);
    for (a, b) in after.transform.m.iter().zip(before.transform.m) {
        assert!((a - b).abs() < 1e-9, "transform {:?} vs {:?}", after.transform, before.transform);
    }
    assert_eq!(before.drawn_interpolation, Some(photocraft_geom::Interpolation::BicubicAutomatic), "the default preference");
    assert_eq!(after.drawn_interpolation, before.drawn_interpolation);
    let (name, src) = photocraft_engine::smart_cmds::contents_of(&back, photocraft_doc::LayerId(bid)).expect("the contents are available");
    let inner = decode_source(&name, &src).unwrap();
    assert_eq!((inner.size, inner.layers.len()), (nested.size, nested.layers.len()));
    // It re-renders where it was placed.
    let mut l = back.layer(photocraft_doc::LayerId(bid)).unwrap().clone();
    assert!(refresh_layer(&back, &mut l).unwrap());
    let mut rerendered = back.clone();
    *rerendered.layer_mut(photocraft_doc::LayerId(bid)).unwrap() = l;
    let d = max_diff(&photocraft_compose::flatten(&rerendered).px, &photocraft_compose::flatten(&doc).px);
    assert!(d <= 2.0 / 255.0, "re-render differs by {d}");
    // And Edit Contents (the double-click) opens the nested document.
    let mut s2 = Session::new();
    s2.add_document(back, None);
    s2.select_layer(photocraft_doc::LayerId(bid)).unwrap();
    s2.execute("layer.smartObjects.editContents", json!({})).unwrap();
    assert_eq!(s2.active().unwrap().doc.size, nested.size);
}

/// CS2 can warp a smart object, and `PlLd` keeps the warp after the corners. Now that a
/// `PlLd`-only layer's contents are available, Free Transform, Image Size and mode changes
/// re-render it from them: it must come back warped, not silently unwarped (#2465).
#[test]
fn cs2_plld_only_warped_smart_object_stays_warped() {
    let mut s = session(8);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap().0;
    s.execute("edit.transform", json!({"layer": id, "matrix": [0.75, 0, 0, 0.75, 10, 4]})).unwrap();
    s.execute("layer.smartObjects.warp", json!({"style": "wave", "bend": 60})).unwrap();
    let doc = s.active().unwrap().doc.clone();
    let (_, before) = smart(&doc);
    assert!(before.warp.is_some());

    let back = photocraft_io::import("cs2.psd", &cs2_layout(&doc)).unwrap().document;
    let (bid, after) = smart(&back);
    assert_eq!(after.warp, before.warp);
    assert!(photocraft_engine::smart_cmds::contents_of(&back, photocraft_doc::LayerId(bid)).is_ok(), "the contents are available");
    // Re-rendered from its source, it is still warped where it was placed.
    let rerender = |warp| {
        let mut l = back.layer(photocraft_doc::LayerId(bid)).unwrap().clone();
        let LayerContent::Smart(sm) = &mut l.content else { panic!() };
        sm.warp = warp;
        assert!(refresh_layer(&back, &mut l).unwrap());
        let mut d = back.clone();
        *d.layer_mut(photocraft_doc::LayerId(bid)).unwrap() = l;
        max_diff(&photocraft_compose::flatten(&d).px, &photocraft_compose::flatten(&doc).px)
    };
    let d = rerender(after.warp.clone());
    assert!(d <= 2.0 / 255.0, "re-render differs by {d}");
    assert!(rerender(None) > 0.1, "an unwarped re-render would differ visibly");
}

/// A CS2 `PlLd`-only smart object is saved as it was while nothing changed it, and with its
/// current placement once it is moved: the old record was written back unchanged, so the save
/// reopened at the old place (#2465).
#[test]
fn cs2_plld_only_smart_object_saves_its_new_transform() {
    let mut s = session(8);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap().0;
    s.execute("edit.transform", json!({"layer": id, "matrix": [0.75, 0, 0, 0.75, 10, 4]})).unwrap();
    let cs2 = cs2_layout(&s.active().unwrap().doc);
    let plld = |bytes: &[u8]| {
        let f = craft_psd::PsdFile::from_bytes(bytes).unwrap();
        let rec = f.layers().iter().find(|l| l.block(b"PlLd").is_some()).cloned().expect("a placed layer");
        (rec.block(b"PlLd").unwrap().data.clone(), rec.block(b"SoLd").is_some())
    };
    let back = photocraft_io::import("cs2.psd", &cs2).unwrap().document;
    let (bid, _) = smart(&back);

    // Unedited: the CS2 record is written back as it was.
    let same = photocraft_io::export(&back, "psd", &Default::default()).unwrap().bytes;
    assert_eq!(plld(&same), (plld(&cs2).0, false));

    // Moved and scaled: written with the new placement, and it reopens there.
    let mut s2 = Session::new();
    s2.add_document(back, None);
    s2.execute("edit.transform", json!({"layer": bid, "matrix": [0.5, 0, 0, 0.5, 20, 12]})).unwrap();
    let edited = s2.active().unwrap().doc.clone();
    let (_, want) = smart(&edited);
    let saved = photocraft_io::export(&edited, "psd", &Default::default()).unwrap().bytes;
    assert!(structure_errors(&saved).is_empty(), "{:?}", structure_errors(&saved));
    assert_ne!(plld(&saved).0, plld(&cs2).0, "the old PlLd record was written back");
    let again = photocraft_io::import("again.psd", &saved).unwrap().document;
    let (aid, got) = smart(&again);
    for (a, b) in got.transform.m.iter().zip(want.transform.m) {
        assert!((a - b).abs() < 1e-9, "transform {:?} vs {:?}", got.transform, want.transform);
    }
    assert!(photocraft_engine::smart_cmds::contents_of(&again, photocraft_doc::LayerId(aid)).is_ok(), "the contents are available");
}

/// Photoshop stores a smart object's filtered pixels without its filter mask and mixes the
/// unfiltered ones back in through the mask (`compose::filter_mask`): the layer record we write
/// holds the filtered pixels wherever the mask shows any of the filter, and opening the file
/// mixes them back to what the document showed.
#[test]
fn a_soft_filter_mask_is_stored_the_way_photoshop_stores_it() {
    use photocraft_doc::LayerMask;
    use photocraft_raster::Surface;
    let mut s = session(8);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 4})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap();
    // A mask ramping from hiding the blur (left) to showing it (right).
    s.edit("mask", |doc, _| {
        let snapshot = doc.clone();
        let l = doc.layer_mut(id).unwrap();
        let LayerContent::Smart(sm) = &mut l.content else { panic!("smart") };
        let mut m = LayerMask::reveal_all();
        m.surface = Surface::new(photocraft_color::PixelFormat::GRAY8);
        let r = Rect::new(0, 0, W, H);
        m.surface.write_region(r, &(0..H).flat_map(|_| (0..W).map(|x| x as f32 / (W - 1) as f32)).collect::<Vec<_>>());
        sm.filter_mask = Some(m);
        refresh_layer(&snapshot, l).map(|_| ())
    })
    .unwrap();
    let doc = s.active().unwrap().doc.clone();
    let (_, sm) = smart(&doc);
    let mixed = sm.cache.clone().unwrap();
    // The same smart object with the mask switched off: filtered everywhere.
    let mut unmasked = sm.clone();
    unmasked.filter_mask.as_mut().unwrap().enabled = false;
    let filtered = photocraft_engine::smart_cmds::render(&doc, &unmasked).unwrap().unwrap();

    let out = photocraft_io::export(&doc, "psd", &Default::default()).unwrap();
    let file = craft_psd::PsdFile::from_bytes(&out.bytes).unwrap();
    let name = doc.layer(id).unwrap().name.clone();
    let record = (0..file.layers().len()).filter_map(|i| file.layer(i)).find(|l| l.name() == name).unwrap();
    let img = record.rgba8().unwrap();
    // A column where the mask shows about half the blur, over opaque content.
    let (x, y) = (W / 2, 20);
    let at = (((y - img.top) as u32 * img.width + (x - img.left) as u32) * 4) as usize;
    let stored = &img.data[at..at + 4];
    let want = filtered.pixel(x, y);
    let half = mixed.pixel(x, y);
    let gap = (0..3).map(|c| (want[c] - half[c]).abs()).fold(0.0f32, f32::max);
    assert!(gap > 3.0 / 255.0, "the mask's mix must show at ({x}, {y}) for this test to mean anything");
    for c in 0..3 {
        assert!((f32::from(stored[c]) / 255.0 - want[c]).abs() <= 1.5 / 255.0, "channel {c}: stored {stored:?}, filtered {want:?}, mixed {half:?}");
    }
    // Opening the file mixes the unfiltered pixels back in: it shows what the document showed.
    let back = photocraft_io::import("x.psd", &out.bytes).unwrap().document;
    let d = max_diff(&photocraft_compose::flatten(&back).px, &photocraft_compose::flatten(&doc).px);
    assert!(d <= 2.0 / 255.0, "re-opened differs by {d}");
}

/// Image › Adjustments › Hue/Saturation on a smart object is a smart filter that Photoshop saves
/// as an `HStr` filter (#6267): it is written in that layout, opens as the same command and
/// params, and re-renders adjusted instead of passing the source through.
#[test]
fn hue_saturation_smart_filter_survives_psd_and_re_renders() {
    for depth in [8, 16, 32] {
        let mut s = session(depth);
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        let plain = smart(&s.active().unwrap().doc).1.cache.unwrap();
        let params = json!({"hue": 40, "saturation": -30, "lightness": 10, "colorize": false,
                            "greens": {"hue": -20, "saturation": 15, "lightness": -5, "range": [75, 105, 135, 165]}});
        s.execute("image.adjustments.hueSaturation", params.clone()).unwrap();
        let doc = s.active().unwrap().doc.clone();
        let (_, before) = smart(&doc);
        assert_eq!(before.smart_filters.len(), 1);
        assert_eq!(before.smart_filters[0].command, "image.adjustments.hueSaturation");
        let adjusted = before.cache.clone().unwrap();
        assert!(plain.pixel(20, 20) != adjusted.pixel(20, 20), "depth {depth}: the filter changes pixels");

        let out = photocraft_io::export(&doc, "psd", &Default::default()).unwrap();
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
        assert_eq!(structure_errors(&out.bytes), Vec::<String>::new());
        keep(&format!("hue-sat-{depth}.psd"), &out.bytes);
        let back = photocraft_io::import("hue-sat.psd", &out.bytes).unwrap().document;
        let (bid, after) = smart(&back);
        assert_eq!(after.smart_filters.len(), 1);
        let f = &after.smart_filters[0];
        assert_eq!(f.command, "image.adjustments.hueSaturation", "depth {depth}: {}", f.params);
        for (k, v) in params.as_object().unwrap() {
            assert_eq!(&f.params[k], v, "depth {depth}: {k}");
        }
        // Re-rendered from the source (as replaceContents / relink do), the filter still applies.
        let mut l = back.layer(photocraft_doc::LayerId(bid)).unwrap().clone();
        assert!(refresh_layer(&back, &mut l).unwrap());
        let LayerContent::Smart(sm) = &l.content else { panic!("smart") };
        let cache = sm.cache.as_ref().unwrap();
        for (x, y) in [(20, 20), (40, 30), (70, 50)] {
            let (a, b) = (cache.pixel(x, y), adjusted.pixel(x, y));
            assert!((0..4).all(|c| (a[c] - b[c]).abs() <= 1.0 / 255.0 + 1e-6), "depth {depth} at {x},{y}: {a:?} vs {b:?}");
        }
    }
}

/// `doc` saved as PSD with each placed layer's stored size (`Sz  ` in `SoLd`) set to `k` times its
/// contents' pixel size, its corners and pixels kept: the file frames the same art in the same
/// place, by a stored size that isn't the contents' pixel size.
pub(crate) fn with_stored_size_scaled(doc: &Document, k: f64) -> Vec<u8> {
    use craft_psd::descriptor::{Descriptor, Id, Value, VersionedDescriptor};
    let out = photocraft_io::export(doc, "psd", &Default::default()).unwrap();
    let mut file = craft_psd::PsdFile::from_bytes(&out.bytes).unwrap();
    let mut scaled = 0;
    for rec in file.layers_mut() {
        for b in rec.blocks.iter_mut().filter(|b| &b.key == b"SoLd") {
            let mut d = photocraft_io::smart_map::sold_descriptor(&b.data).expect("a soLD descriptor");
            let (w, h) = photocraft_io::smart_map::stored_size(&d).expect("a stored size");
            let sz = Descriptor::new("Pnt ").with("Wdth", Value::Double(w * k)).with("Hght", Value::Double(h * k));
            let item = d.items.iter_mut().find(|(key, _)| key.is("Sz  ")).expect("Sz");
            *item = (Id::new("Sz  "), Value::Descriptor(sz));
            let mut data = b"soLD".to_vec();
            data.extend_from_slice(&4u32.to_be_bytes());
            data.extend(VersionedDescriptor::new(d).to_bytes());
            data.resize(data.len().next_multiple_of(4), 0);
            b.data = data;
            scaled += 1;
        }
    }
    assert_eq!(scaled, 1);
    file.to_bytes().unwrap()
}

/// The visible pixels' box of smart object `id`.
pub(crate) fn shown(doc: &Document, id: u64) -> Rect {
    match &doc.layer(photocraft_doc::LayerId(id)).unwrap().content {
        LayerContent::Smart(sm) => sm.cache.as_ref().expect("rendered").content_bounds(),
        _ => panic!("not a smart object"),
    }
}

/// Every edge of `got` within a pixel of `want`'s.
pub(crate) fn same_frame(got: Rect, want: Rect) -> bool {
    [(got.x0, want.x0), (got.y0, want.y0), (got.x1, want.x1), (got.y1, want.y1)].iter().all(|(a, b)| (a - b).abs() <= 1)
}

/// A mockup's placed layer may store a size (`Sz  `) other than its contents' pixel size; its
/// corners frame that size. Editing the contents and saving them re-renders the layer from them:
/// the art must stay in the frame the file showed it in, not shrink and shift by the two sizes'
/// ratio (#10553).
#[test]
fn edit_contents_keeps_a_psd_placed_layer_in_its_frame() {
    let mut s = session(8);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap().0;
    s.execute("edit.transform", json!({"layer": id, "matrix": [0.75, 0, 0, 0.75, 10, 4]})).unwrap();
    let back = photocraft_io::import("mockup.psd", &with_stored_size_scaled(&s.active().unwrap().doc, 2.0)).unwrap().document;
    let (bid, _) = smart(&back);
    let before = shown(&back, bid);
    assert!(!before.is_empty());

    let mut s2 = Session::new();
    s2.add_document(back, None);
    s2.select_layer(photocraft_doc::LayerId(bid)).unwrap();
    s2.execute("layer.smartObjects.editContents", json!({})).unwrap();
    s2.execute("image.adjustments.invert", json!({})).unwrap();
    s2.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    let parent = s2.documents().iter().position(|d| d.doc.layer(photocraft_doc::LayerId(bid)).is_some()).unwrap();
    let after = shown(&s2.documents()[parent].doc, bid);
    assert!(same_frame(after, before), "the saved contents render at {after:?}, the file showed them at {before:?}");
}

/// Replace Contents on such a layer puts the new art in the frame the old art stood in, and a copy
/// with contents of its own re-renders where the original stands (#10553).
#[test]
fn replace_contents_and_via_copy_keep_a_psd_placed_layer_in_its_frame() {
    let mut s = session(8);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap().0;
    s.execute("edit.transform", json!({"layer": id, "matrix": [0.75, 0, 0, 0.75, 10, 4]})).unwrap();
    let back = photocraft_io::import("mockup.psd", &with_stored_size_scaled(&s.active().unwrap().doc, 2.0)).unwrap().document;
    let (bid, _) = smart(&back);
    let before = shown(&back, bid);
    let (name, bytes) = photocraft_engine::smart_cmds::contents_of(&back, photocraft_doc::LayerId(bid)).unwrap();

    let mut s2 = Session::new();
    s2.add_document(back.clone(), None);
    photocraft_engine::smart_cmds::replace_contents_bytes(&mut s2, photocraft_doc::LayerId(bid), &name, bytes.to_vec()).unwrap();
    let after = shown(&s2.active().unwrap().doc, bid);
    assert!(same_frame(after, before), "the replaced contents render at {after:?}, the file showed them at {before:?}");

    let mut s3 = Session::new();
    s3.add_document(back, None);
    let copy = s3.execute("layer.smartObjects.newSmartObjectViaCopy", json!({"layer": bid})).unwrap()["layer"].as_u64().unwrap();
    let doc = &s3.active().unwrap().doc;
    let mut l = doc.layer(photocraft_doc::LayerId(copy)).unwrap().clone();
    assert!(refresh_layer(doc, &mut l).unwrap());
    let LayerContent::Smart(sm) = &l.content else { panic!() };
    let after = sm.cache.as_ref().unwrap().content_bounds();
    assert!(same_frame(after, before), "the copy re-renders at {after:?}, the original stands at {before:?}");
}

/// Convert to Layers on a PSD placed layer whose stored size (`Sz  `) differs from its contents'
/// pixel size places the unpacked layers in the frame the file showed, both when keeping the
/// transform and when centring unscaled contents with `retainTransforms: false`, and checks
/// `asks_to_retain_transforms` against the restated pixel placement (#25526).
#[test]
fn convert_to_layers_keeps_a_psd_placed_layer_in_its_frame() {
    // Scaled affine placement.
    let mut s = session(8);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap().0;
    let own = shown(&s.active().unwrap().doc, id);
    s.execute("edit.transform", json!({"layer": id, "matrix": [0.75, 0, 0, 0.75, 10, 4]})).unwrap();
    let back = photocraft_io::import("mockup.psd", &with_stored_size_scaled(&s.active().unwrap().doc, 2.0)).unwrap().document;
    let (bid, _) = smart(&back);
    let before = shown(&back, bid);

    let mut s_keep = Session::new();
    s_keep.add_document(back.clone(), None);
    let out = s_keep.execute("layer.smartObjects.convertToLayers", json!({"layer": bid})).unwrap()["layer"].as_u64().unwrap();
    let after = s_keep.active().unwrap().doc.layer(photocraft_doc::LayerId(out)).unwrap().surface().unwrap().content_bounds();
    assert!(same_frame(after, before), "converted layer lands at {after:?}, the file showed it at {before:?}");

    // `retainTransforms: false` centres the unscaled contents on the displayed frame, not on the
    // un-restated stored-size placement.
    let mut s_drop = Session::new();
    s_drop.add_document(back, None);
    let out = s_drop.execute("layer.smartObjects.convertToLayers", json!({"layer": bid, "retainTransforms": false})).unwrap()["layer"].as_u64().unwrap();
    let dropped = s_drop.active().unwrap().doc.layer(photocraft_doc::LayerId(out)).unwrap().surface().unwrap().content_bounds();
    assert_eq!((dropped.width(), dropped.height()), (own.width(), own.height()));
    let centre = |r: Rect| (f64::from(r.x0 + r.x1) / 2.0, f64::from(r.y0 + r.y1) / 2.0);
    let (cx, cy) = centre(dropped);
    let (bx, by) = centre(before);
    assert!((cx - bx).abs() <= 1.0 && (cy - by).abs() <= 1.0, "centred at ({cx}, {cy}), displayed frame centred at ({bx}, {by})");

    // Moved-only placement whose stored `Sz  ` differs from pixel size: not transformed in source
    // pixels, so `asks_to_retain_transforms` stays false and Convert to Layers keeps the frame.
    let mut s_move = session(8);
    s_move.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s_move.execute("layer.translate", json!({"dx": 10, "dy": 4})).unwrap();
    let back_move = photocraft_io::import("moved.psd", &with_stored_size_scaled(&s_move.active().unwrap().doc, 2.0)).unwrap().document;
    let (mid, _) = smart(&back_move);
    let before_move = shown(&back_move, mid);
    assert!(
        !photocraft_engine::smart_cmds::asks_to_retain_transforms(&back_move, back_move.layer(photocraft_doc::LayerId(mid)).unwrap()),
        "a moved-only PSD placed layer is not transformed once restated in source pixels"
    );
    let mut s_move2 = Session::new();
    s_move2.add_document(back_move, None);
    let out = s_move2.execute("layer.smartObjects.convertToLayers", json!({"layer": mid})).unwrap()["layer"].as_u64().unwrap();
    let after_move = s_move2.active().unwrap().doc.layer(photocraft_doc::LayerId(out)).unwrap().surface().unwrap().content_bounds();
    assert!(same_frame(after_move, before_move), "moved layer lands at {after_move:?}, the file showed it at {before_move:?}");

    // Distort / projective placement with scaled `Sz  `.
    let mut s_persp = session(8);
    s_persp.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let id = s_persp.active().unwrap().active_layer.unwrap().0;
    let rect = shown(&s_persp.active().unwrap().doc, id);
    let (x0, y0, x1, y1) = (f64::from(rect.x0), f64::from(rect.y0), f64::from(rect.x1), f64::from(rect.y1));
    let quad = [[x0 + 4.0, y0 + 2.0], [x1 - 2.0, y0 + 4.0], [x1, y1 - 2.0], [x0 + 2.0, y1]];
    s_persp.execute("edit.transform", json!({"layer": id, "rect": [x0, y0, x1, y1], "quad": quad})).unwrap();
    let back_persp = photocraft_io::import("persp.psd", &with_stored_size_scaled(&s_persp.active().unwrap().doc, 2.0)).unwrap().document;
    let (pid, _) = smart(&back_persp);
    let before_persp = shown(&back_persp, pid);
    let mut s_persp2 = Session::new();
    s_persp2.add_document(back_persp, None);
    let out = s_persp2.execute("layer.smartObjects.convertToLayers", json!({"layer": pid})).unwrap()["layer"].as_u64().unwrap();
    let after_persp = s_persp2.active().unwrap().doc.layer(photocraft_doc::LayerId(out)).unwrap().surface().unwrap().content_bounds();
    assert!(same_frame(after_persp, before_persp), "distorted layer lands at {after_persp:?}, the file showed it at {before_persp:?}");
}

/// Convert to Layers on a linked PSD placed layer whose stored size (`Sz  `) differs from its
/// contents' pixel size must restate placement from the already-loaded contents without a second
/// read of the linked file (#25526).
#[test]
fn convert_to_layers_restates_linked_psd_placed_layer_without_rereading_source() {
    use std::cell::Cell;
    thread_local! {
        static LINK_READS: Cell<usize> = const { Cell::new(0) };
    }
    fn allow_one_read(cmd: &str, _params: &serde_json::Value) -> photocraft_engine::Result<()> {
        if cmd == "layer.smartObjects.updateModifiedContent" {
            let reads = LINK_READS.with(|c| {
                let n = c.get() + 1;
                c.set(n);
                n
            });
            if reads > 1 {
                return Err(photocraft_engine::EngineError::Other("unexpected second read of linked file".into()));
            }
        }
        Ok(())
    }

    let dir = tempfile::tempdir().unwrap();
    let mut s = session(8);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let id = s.active().unwrap().active_layer.unwrap().0;
    let own = shown(&s.active().unwrap().doc, id);
    s.execute("edit.transform", json!({"layer": id, "matrix": [0.75, 0, 0, 0.75, 10, 4]})).unwrap();
    let mut back = photocraft_io::import("linked-mockup.psd", &with_stored_size_scaled(&s.active().unwrap().doc, 2.0)).unwrap().document;
    let (bid, sm) = smart(&back);
    let before = shown(&back, bid);
    let (name, bytes) = source_bytes(&back.metadata, &sm.source).unwrap();
    let path = dir.path().join(name);
    std::fs::write(&path, &*bytes).unwrap();
    let path = path.to_str().unwrap().to_string();
    let LayerContent::Smart(sm_mut) = &mut back.layer_mut(photocraft_doc::LayerId(bid)).unwrap().content else { panic!("smart") };
    sm_mut.source = SmartSource::Linked { path };

    // Keep transform: must read the linked file once and still place unpacked pixels in `before`.
    LINK_READS.with(|c| c.set(0));
    let mut s_keep = Session::new();
    s_keep.authorize = Some(allow_one_read);
    s_keep.add_document(back.clone(), None);
    let out = s_keep.execute("layer.smartObjects.convertToLayers", json!({"layer": bid})).unwrap()["layer"].as_u64().unwrap();
    assert_eq!(LINK_READS.with(Cell::get), 1, "linked file must be read once when converting to layers");
    let after = s_keep.active().unwrap().doc.layer(photocraft_doc::LayerId(out)).unwrap().surface().unwrap().content_bounds();
    assert!(same_frame(after, before), "converted linked layer lands at {after:?}, the file showed it at {before:?}");

    // `retainTransforms: false`: must also read once and centre unscaled contents on `before`.
    LINK_READS.with(|c| c.set(0));
    let mut s_drop = Session::new();
    s_drop.authorize = Some(allow_one_read);
    s_drop.add_document(back, None);
    let out = s_drop.execute("layer.smartObjects.convertToLayers", json!({"layer": bid, "retainTransforms": false})).unwrap()["layer"].as_u64().unwrap();
    assert_eq!(LINK_READS.with(Cell::get), 1, "linked file must be read once with retainTransforms: false");
    let dropped = s_drop.active().unwrap().doc.layer(photocraft_doc::LayerId(out)).unwrap().surface().unwrap().content_bounds();
    assert_eq!((dropped.width(), dropped.height()), (own.width(), own.height()));
    let centre = |r: Rect| (f64::from(r.x0 + r.x1) / 2.0, f64::from(r.y0 + r.y1) / 2.0);
    let (cx, cy) = centre(dropped);
    let (bx, by) = centre(before);
    assert!((cx - bx).abs() <= 1.0 && (cy - by).abs() <= 1.0, "centred at ({cx}, {cy}), displayed frame centred at ({bx}, {by})");
}

/// When a PSD placed layer's stored `Sz  ` matches a fractional native `vector_preview` frame
/// (e.g. `8.3 × 6.2`) while its decoded contents canvas is whole pixels (`8 × 6`), `place` scales
/// the contents by `F/C`, so `asks_to_retain_transforms` must also return `true` (#25526).
#[test]
fn asks_to_retain_transforms_matches_place_for_fractional_vector_preview() {
    use std::sync::Arc;

    use photocraft_color::{ColorMode, SampleType};
    use photocraft_doc::{Layer, VectorPreview};
    use photocraft_geom::{Affine, Size};
    use photocraft_raster::Surface;

    // Build a real decodable PDF source whose decoded canvas is whole pixels (8 × 6 at 300 DPI).
    let mut src_doc = Document::new("art", Size::new(8, 6), ColorMode::Rgb, SampleType::U8);
    src_doc.resolution_dpi = 300.0;
    let mut fill = Surface::new(src_doc.pixel_format());
    fill.fill_rect(Rect::new(0, 0, 8, 6), &[1.0, 0.0, 0.0, 1.0]);
    src_doc.layers.push(Layer::new("art", LayerContent::Raster(fill)));
    let pdf = photocraft_io::export(&src_doc, "pdf", &Default::default()).unwrap().bytes;
    let decoded = decode_source("Artwork.pdf", &pdf).unwrap().bounds();
    let (cw, ch) = (decoded.width(), decoded.height());
    assert!(cw > 0 && ch > 0, "decoded PDF canvas is non-empty: {decoded:?}");

    // Attach a fractional vector preview `(cw + 0.3) × (ch + 0.2)` with identity raw transform.
    let (fw, fh) = (f64::from(cw) + 0.3, f64::from(ch) + 0.2);
    let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{fw}" height="{fh}"><rect width="{cw}" height="{ch}" fill="red"/></svg>"#);
    let mut doc = Document::new("host", Size::new(cw + 16, ch + 16), ColorMode::Rgb, SampleType::U8);
    let mut cache = Surface::new(doc.pixel_format());
    cache.fill_rect(Rect::new(0, 0, cw as i32, ch as i32), &[1.0, 0.0, 0.0, 1.0]);
    let mut sm = SmartObject::new(SmartSource::Embedded { file_name: "Artwork.pdf".into(), bytes: Arc::new(pdf.clone()) }, Affine::IDENTITY, Some(cache));
    sm.vector_preview = Some(VectorPreview { source_hash: *blake3::hash(&pdf).as_bytes(), svg: Arc::new(svg.into_bytes()) });
    doc.layers.push(Layer::new("Artwork", LayerContent::Smart(sm)));

    // PSD export writes the fractional preview size `(fw, fh)` into `SoLd`'s `Sz  ` and keeps `pcVP`.
    let out = photocraft_io::export(&doc, "psd", &Default::default()).unwrap();
    let back = photocraft_io::import("fractional.psd", &out.bytes).unwrap().document;
    let (bid, back_sm) = smart(&back);
    let placed = photocraft_io::smart_map::parse_sold(back_sm.psd_raw.as_ref().unwrap()).unwrap();
    assert_eq!(photocraft_io::smart_map::stored_size(&placed.descriptor), Some((fw, fh)));
    assert_eq!(back_sm.transform, Affine::IDENTITY, "raw PSD placement is identity");
    assert!(
        photocraft_engine::smart_cmds::asks_to_retain_transforms(&back, back.layer(photocraft_doc::LayerId(bid)).unwrap()),
        "prompt must agree with place when Sz ({fw}x{fh}) differs from decoded canvas ({cw}x{ch})"
    );
}

/// Convert to Layers embeds nested PSD placed layers and drops their `SoLd` records: a nested
/// placed layer whose stored `Sz  ` differs from its contents' pixel size must have its placement
/// restated in source pixels before its record is dropped (#25526).
#[test]
fn convert_to_layers_restates_nested_psd_placed_layer_when_embedding() {
    let mut inner = session(8);
    inner.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let inner_id = inner.active().unwrap().active_layer.unwrap().0;
    inner.execute("edit.transform", json!({"layer": inner_id, "matrix": [0.75, 0, 0, 0.75, 10, 4]})).unwrap();
    let inner_psd = with_stored_size_scaled(&inner.active().unwrap().doc, 2.0);
    let inner_back = photocraft_io::import("inner.psd", &inner_psd).unwrap().document;
    let (inner_bid, _) = smart(&inner_back);
    let inner_before = shown(&inner_back, inner_bid);

    // Outer document placing `inner.psd` (96x64) at (12, 8) at 1:1 scale.
    let make_outer = || {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 160, "height": 120})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        s.edit("paint", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(12, 8, 12 + W, 8 + H), &[1.0, 1.0, 1.0, 1.0]);
            Ok(())
        })
        .unwrap();
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        let outer_id = s.active().unwrap().active_layer.unwrap();
        photocraft_engine::smart_cmds::replace_contents_bytes(&mut s, outer_id, "inner.psd", inner_psd.clone()).unwrap();
        (s, outer_id.0)
    };

    // Whole-pixel shift path: `embed_nested` embeds and detaches the nested PSD smart object;
    // re-rendering it afterwards must keep it in the frame it occupied.
    let (mut s_shift, outer_id) = make_outer();
    let expected_shift = Rect::new(inner_before.x0 + 12, inner_before.y0 + 8, inner_before.x1 + 12, inner_before.y1 + 8);
    s_shift.execute("layer.smartObjects.convertToLayers", json!({"layer": outer_id})).unwrap();
    let doc = &s_shift.active().unwrap().doc;
    let (nested_id, nested_sm) = smart(doc);
    assert!(nested_sm.psd_raw.is_none(), "embed_nested detached the nested PSD record");
    assert!(matches!(nested_sm.source, SmartSource::Embedded { .. }), "embed_nested embedded the nested source");
    let mut nested = doc.layer(photocraft_doc::LayerId(nested_id)).unwrap().clone();
    assert!(refresh_layer(doc, &mut nested).unwrap());
    let LayerContent::Smart(refreshed) = &nested.content else { panic!("smart") };
    let after_shift = refreshed.cache.as_ref().unwrap().content_bounds();
    assert!(same_frame(after_shift, expected_shift), "nested smart object re-renders at {after_shift:?}, expected {expected_shift:?}");

    // Scaled outer placement: `place` transforms and immediately re-renders the nested smart object.
    let (mut s_scale, outer_id) = make_outer();
    s_scale.execute("edit.transform", json!({"layer": outer_id, "scaleX": 80, "scaleY": 80})).unwrap();
    let outer_before = shown(&s_scale.active().unwrap().doc, outer_id);
    s_scale.execute("layer.smartObjects.convertToLayers", json!({"layer": outer_id})).unwrap();
    let doc = &s_scale.active().unwrap().doc;
    let (_, nested_sm) = smart(doc);
    let after_scale = nested_sm.cache.as_ref().unwrap().content_bounds();
    // The nested smart object sits inside the outer smart object's frame; its size should be ~80%
    // of `inner_before`, not halved again by the un-restated stored size.
    let want_w = (f64::from(inner_before.width()) * 0.8).round() as u32;
    let want_h = (f64::from(inner_before.height()) * 0.8).round() as u32;
    assert!(
        after_scale.width().abs_diff(want_w) <= 2 && after_scale.height().abs_diff(want_h) <= 2,
        "scaled nested smart object is {}x{}, expected ~{want_w}x{want_h} inside {outer_before:?}",
        after_scale.width(),
        after_scale.height()
    );
}

/// Convert to Layers restates a nested PSD placed layer through `restate_units`, so an imported
/// Puppet Warp mesh that matched the placement before embedding keeps matching afterwards (without
/// changing its document-space vertices), while a later real transform still invalidates it.
#[test]
fn convert_to_layers_preserves_nested_puppet_mesh_placement_when_embedding() {
    let mut inner = session(8);
    inner.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let inner_id = inner.active().unwrap().active_layer.unwrap().0;
    inner.execute("edit.transform", json!({"layer": inner_id, "matrix": [0.75, 0, 0, 0.75, 10, 4]})).unwrap();
    let inner_psd = with_stored_size_scaled(&inner.active().unwrap().doc, 2.0);
    let mut inner_doc = photocraft_io::import("inner.psd", &inner_psd).unwrap().document;
    let (inner_bid, _) = smart(&inner_doc);
    let pins = json!([{"src": [30, 25], "dst": [36, 29]}]);
    let verts = json!([[8.0, 8.0], [62.0, 8.0], [62.0, 42.0], [8.0, 42.0]]);
    let deformed = json!([[8.0, 8.0], [64.0, 9.0], [62.0, 42.0], [8.0, 42.0]]);
    let was = {
        let LayerContent::Smart(sm) = &mut inner_doc.layer_mut(photocraft_doc::LayerId(inner_bid)).unwrap().content else { panic!("smart") };
        let placement = sm.placement_json();
        let mesh = json!({"pins": pins, "verts": verts, "deformed": deformed, "tris": [[0, 1, 2], [0, 2, 3]], "placement": placement});
        sm.smart_filters.push(photocraft_doc::SmartFilter {
            command: "layer.smartObjects.puppetWarp".into(),
            params: json!({"pins": pins, "interpolation": "bilinear", "mesh": mesh}),
            blend: photocraft_doc::BlendMode::Normal,
            opacity: 1.0,
            visible: true,
        });
        placement
    };
    let inner_pcraft = photocraft_io::export(&inner_doc, "pcraft", &Default::default()).unwrap().bytes;

    // Place the `.pcraft` contents at identity so only `embed_nested`'s units-only restatement moves the nested layer.
    let mut s = Session::new();
    s.execute("file.new", json!({"width": W, "height": H})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, W, H), &[1.0, 1.0, 1.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let outer_id = s.active().unwrap().active_layer.unwrap();
    photocraft_engine::smart_cmds::replace_contents_bytes(&mut s, outer_id, "inner.pcraft", inner_pcraft).unwrap();

    s.execute("layer.smartObjects.convertToLayers", json!({"layer": outer_id.0})).unwrap();
    let doc = &s.active().unwrap().doc;
    let (nested_id, nested_sm) = smart(doc);
    assert!(nested_sm.psd_raw.is_none(), "embed_nested detached the nested PSD record");
    assert!(matches!(nested_sm.source, SmartSource::Embedded { .. }), "embed_nested embedded the nested source");
    assert_ne!(nested_sm.placement_json(), was, "embed_nested restated the nested placement");
    assert_eq!(nested_sm.smart_filters[0].params["mesh"]["placement"], nested_sm.placement_json(), "mesh placement follows restatement");
    assert_eq!(nested_sm.smart_filters[0].params["mesh"]["verts"], verts, "document-space vertices are unchanged");
    assert_eq!(nested_sm.smart_filters[0].params["mesh"]["deformed"], deformed, "deformed vertices are unchanged");
    let kept = photocraft_engine::commands::distort_cmds::placed_puppet_params("layer.smartObjects.puppetWarp", &nested_sm.smart_filters[0].params, &nested_sm);
    assert!(kept.get("mesh").is_some(), "stored mesh remains valid after units-only restatement");

    let mut nested = doc.layer(photocraft_doc::LayerId(nested_id)).unwrap().clone();
    assert!(refresh_layer(doc, &mut nested).unwrap());
    let LayerContent::Smart(refreshed) = &nested.content else { panic!("smart") };
    let after_refresh =
        photocraft_engine::commands::distort_cmds::placed_puppet_params("layer.smartObjects.puppetWarp", &refreshed.smart_filters[0].params, refreshed);
    assert!(after_refresh.get("mesh").is_some(), "stored mesh remains valid across refresh");

    // A later actual transform still invalidates the stored mesh.
    s.execute("edit.transform", json!({"layer": nested_id, "matrix": [1.0, 0.0, 0.0, 1.0, 5.0, 0.0]})).unwrap();
    let (_, moved_sm) = smart(&s.active().unwrap().doc);
    let invalidated =
        photocraft_engine::commands::distort_cmds::placed_puppet_params("layer.smartObjects.puppetWarp", &moved_sm.smart_filters[0].params, &moved_sm);
    assert!(invalidated.get("mesh").is_none(), "a later transform invalidates the stored mesh");
}

/// #10518: a PSD opened in a fresh session with an original smart object ("Design") and two
/// copies of it, both named "Fold", whose warp is stored in a style PhotoCraft can't read.
/// Returns the session, the import warnings, the copies' ids and the original's id.
fn unreadable_warp_copies() -> (Session, Vec<String>, Vec<u64>, u64) {
    use photocraft_geom::warp::{Warp, WarpStyle};
    let mut s = session(8);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let original = s.active().unwrap().active_layer.unwrap();
    let mut copies = Vec::new();
    for _ in 0..2 {
        let copy = s.execute("layer.duplicate", json!({"layer": original.0})).unwrap()["layer"]
            .as_u64()
            .map_or_else(|| s.active().unwrap().active_layer.unwrap(), photocraft_doc::LayerId);
        copies.push(copy);
    }
    assert!(copies[0] != copies[1] && !copies.contains(&original), "two new copies: {copies:?}");
    s.edit("warp the copies", |doc, _| {
        for &copy in &copies {
            let l = doc.layer_mut(copy).unwrap();
            l.name = "Fold".into();
            let LayerContent::Smart(sm) = &mut l.content else { panic!("smart") };
            sm.warp = Some(Warp::preset(WarpStyle::Arc, 50.0, [0.0, 0.0, 72.0, 52.0]));
        }
        Ok(())
    })
    .unwrap();
    s.edit("name the original", |doc, _| {
        doc.layer_mut(original).unwrap().name = "Design".into();
        Ok(())
    })
    .unwrap();
    let psd = photocraft_io::export(&s.active().unwrap().doc, "psd", &Default::default()).unwrap().bytes;
    // The copy's warp as a style PhotoCraft doesn't know (same length, so the file stays well formed).
    let (from, to) = (b"warpArc".as_slice(), b"warpZzz".as_slice());
    let at: Vec<usize> = psd.windows(from.len()).enumerate().filter(|(_, w)| *w == from).map(|(i, _)| i).collect();
    assert!(!at.is_empty(), "the copy's warp is in the file");
    let mut psd = psd;
    for i in at {
        psd[i..i + to.len()].copy_from_slice(to);
    }
    let opened = photocraft_io::import("linked-copies.psd", &psd).unwrap();
    let warnings = opened.warnings.clone();
    let mut s2 = Session::new();
    s2.add_document(opened.document, None);
    let doc = &s2.active().unwrap().doc;
    let folds: Vec<u64> = doc.walk().into_iter().filter(|(_, _, l)| l.name == "Fold").map(|(_, _, l)| l.id.0).collect();
    let design = doc.walk().into_iter().find(|(_, _, l)| l.name == "Design").unwrap().2.id.0;
    (s2, warnings, folds, design)
}

/// The warp lines of a command result's `warnings`: exactly one per copy in `folds`, each naming
/// that copy's id, and none for the original.
fn assert_one_warp_line_per_copy(out: &serde_json::Value, folds: &[u64]) {
    let warnings: Vec<&str> = out["warnings"].as_array().unwrap().iter().filter_map(serde_json::Value::as_str).collect();
    let warp_lines: Vec<&&str> = warnings.iter().filter(|w| w.contains("\"Fold\"") && w.contains("warp")).collect();
    assert_eq!(warp_lines.len(), folds.len(), "each copy's flat re-render is reported: {out}");
    for id in folds {
        let tag = format!("(id {id})");
        assert!(warp_lines.iter().filter(|w| w.contains(&tag)).count() == 1, "copy {id} is named in its own line: {out}");
    }
    assert!(!warnings.iter().any(|w| w.contains("\"Design\"")), "the original's placement reads: {out}");
}

/// #10518: a linked copy whose PSD warp PhotoCraft can't read opens with the warped pixels the
/// file stored, so nothing looks wrong until Replace Contents re-renders it from the new source
/// without that warp. Both steps say so; the original, whose placement reads, stays quiet. Two
/// such copies share one name, as mockup copies often do: each still gets its own line.
#[test]
fn a_linked_copy_with_an_unreadable_psd_warp_is_reported_on_open_and_replace() {
    let dir = std::env::temp_dir().join(format!("pcraft-10518-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (mut s2, opened, folds, design_id) = unreadable_warp_copies();
    let on_open: Vec<&String> = opened.iter().filter(|w| w.contains("warp could not be read")).collect();
    assert!(on_open.len() == 2 && on_open.iter().all(|w| w.contains("\"Fold\"")), "{opened:?}");
    let ids: Vec<u64> =
        s2.active().unwrap().doc.walk().into_iter().filter(|(_, _, l)| matches!(l.content, LayerContent::Smart(_))).map(|(_, _, l)| l.id.0).collect();
    assert_eq!(ids.len(), 3, "every instance comes back as a smart object");
    assert_eq!(folds.len(), 2, "both copies keep their name");
    for id in &folds {
        let tag = format!("(id {id})");
        assert_eq!(on_open.iter().filter(|w| w.contains(&tag)).count(), 1, "copy {id} is named in its own line on open: {opened:?}");
    }
    let design = dir.join("design.png");
    let png = Document::with_background(
        "d",
        photocraft_geom::Size::new(72, 52),
        photocraft_color::ColorMode::Rgb,
        photocraft_color::SampleType::U8,
        photocraft_color::Color::rgba(1.0, 0.0, 0.0, 1.0),
    );
    std::fs::write(&design, photocraft_io::export(&png, "png", &Default::default()).unwrap().bytes).unwrap();
    let out = s2.execute("layer.smartObjects.replaceContents", json!({"layer": design_id, "path": design.to_str().unwrap()})).unwrap();
    let mut instances: Vec<u64> = out["instances"].as_array().unwrap().iter().filter_map(serde_json::Value::as_u64).collect();
    instances.sort_unstable();
    let mut want = ids.clone();
    want.sort_unstable();
    assert_eq!(instances, want, "the copies are replaced too: {out}");
    assert_one_warp_line_per_copy(&out, &folds);
    std::fs::remove_dir_all(&dir).ok();
}

/// #10518: saving an Edit Contents document re-renders every instance from the saved contents,
/// so the copies whose PSD warp can't be read are drawn flat there too, and the save says so.
#[test]
fn saving_edited_contents_reports_copies_with_an_unreadable_psd_warp() {
    let (mut s, _, folds, design) = unreadable_warp_copies();
    assert_eq!(folds.len(), 2, "both copies keep their name");
    s.execute("layer.smartObjects.editContents", json!({"layer": design})).unwrap();
    let out = s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    assert_eq!(out["updated"], true, "{out}");
    assert_one_warp_line_per_copy(&out, &folds);
}

/// #10518: Embed All Linked re-renders every linked instance from the embedded file, so the
/// copies whose PSD warp can't be read are drawn flat, and its `warnings` say so per copy.
#[test]
fn embed_all_linked_reports_copies_with_an_unreadable_psd_warp() {
    let dir = std::env::temp_dir().join(format!("pcraft-10518-embed-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (mut s, _, folds, design) = unreadable_warp_copies();
    assert_eq!(folds.len(), 2, "both copies keep their name");
    // As a placed layer linked to a file on disk (`SoLE` with an external item) opens: every
    // instance points at the file and keeps its placed-layer data.
    let doc = &s.active().unwrap().doc;
    let LayerContent::Smart(sm) = &doc.layer(photocraft_doc::LayerId(design)).unwrap().content else { panic!("smart") };
    let (name, bytes) = source_bytes(&doc.metadata, &sm.source).unwrap();
    let path = dir.join(name).to_str().unwrap().to_string();
    std::fs::write(&path, &*bytes).unwrap();
    let smart_ids: Vec<_> = doc.walk().into_iter().filter(|(_, _, l)| matches!(l.content, LayerContent::Smart(_))).map(|(_, _, l)| l.id).collect();
    s.edit("link to the file", |doc, _| {
        for &id in &smart_ids {
            let LayerContent::Smart(sm) = &mut doc.layer_mut(id).unwrap().content else { panic!("smart") };
            sm.source = SmartSource::Linked { path: path.clone() };
        }
        Ok(())
    })
    .unwrap();
    let out = s.execute("layer.smartObjects.embedAllLinked", json!({})).unwrap();
    let embedded = out["embedded"].as_array().unwrap();
    assert!(folds.iter().all(|id| embedded.contains(&json!(id))), "the copies were linked and are embedded now: {out}");
    assert_one_warp_line_per_copy(&out, &folds);
    std::fs::remove_dir_all(&dir).ok();
}
