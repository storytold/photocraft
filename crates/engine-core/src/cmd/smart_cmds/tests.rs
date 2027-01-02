use super::*;

mod edge_coverage;
mod filter_mask_paint;
mod raster_profile;
mod replace_fit;
#[path = "replace_selection_tests.rs"]
mod replace_selection_tests;
mod selection;
mod source_flatten;
mod stack_cache;
mod svg_profile;
mod svg_stack_completeness;

#[test]
fn mockup_inputs_follow_moves_and_replacements_and_psd_keeps_the_appearance() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": W, "height": H, "mode": "rgb", "depth": 8})).unwrap();
    let base = s.active().unwrap().active_layer.unwrap();
    let art = s
        .edit("Mockup fixture", |doc, _| {
            let fmt = doc.pixel_format();
            let base = doc.layer_mut(base).unwrap();
            base.locks = Default::default();
            base.surface_mut().unwrap().fill_rect(Rect::new(0, 0, W, H), &[0., 0., 0., 1.]);
            let mut art = Layer::raster("Artwork", fmt);
            art.surface_mut().unwrap().fill_rect(Rect::new(8, 12, 24, 28), &[1., 1., 1., 1.]);
            let id = art.id;
            doc.layers.push(art);
            Ok(id)
        })
        .unwrap();
    s.execute("layer.select", json!({"layers": [base.0, art.0]})).unwrap();
    assert!(s.execute("layer.convertToMockup", json!({"mode": "architecture"})).is_err());
    let converted = s.execute("layer.convertToMockup", json!({"mode": "fabric"})).unwrap();
    let mockup = LayerId(converted["layer"].as_u64().unwrap());
    assert_eq!(converted["depthSource"], "luminance");
    let doc = &s.active().unwrap().doc;
    let settings = &super::filters::smart(doc, mockup).unwrap().smart_filters[0].params;
    for (key, value) in [
        ("__mockupDepth", 80),
        ("__mockupLighting", 0),
        ("__mockupTexture", 50),
        ("__mockupAccent", 50),
        ("__mockupNormals", 50),
        ("__mockupSegmentation", 0),
        ("__mockupColorMask", 0),
        ("__mockupColorTolerance", 50),
    ] {
        assert_eq!(settings[key], value, "{key}");
    }
    s.execute("layer.smartFilter.setParams", json!({"layer": mockup.0, "index": 0, "params": {"__mockupDepth": 0}})).unwrap();

    let read = |doc: &Document| doc.layer(mockup).unwrap().surface().unwrap().rgba(16, 20);
    let doc = &s.active().unwrap().doc;
    let before = read(doc);
    let preview = crate::layer_multi_cmds::moved(doc, &[base], 32, 0).unwrap();
    s.execute("layer.translate", json!({"layer": base.0, "dx": 32, "dy": 0})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert!(read(doc)[0] > before[0]);
    assert_eq!(read(doc), read(&preview));
    assert_eq!(super::filters::smart(doc, mockup).unwrap().smart_filters[0].params, super::filters::smart(&preview, mockup).unwrap().smart_filters[0].params);

    let replaced = s.execute("layer.smartObjects.convertToSmartObject", json!({"layer": base.0})).unwrap();
    let doc = &s.active().unwrap().doc;
    let LayerContent::Smart(sm) = &doc.layer(mockup).unwrap().content else { panic!("expected a mockup") };
    assert_eq!(sm.smart_filters[0].params["__mockupBaseLayer"], replaced["layer"]);

    assert!(!crate::file_cmds::holds_at(doc, "test.psd"));
    assert!(crate::file_cmds::holds_at(doc, "test.pcraft"));
    let exported = photocraft_io::export(doc, "test.psd", &Default::default()).unwrap();
    assert!(exported.warnings.iter().any(|w| w.contains("mockup written as pixels")));
    let reopened = photocraft_io::import("test.psd", &exported.bytes).unwrap().document;
    let layer = reopened.layers.iter().find(|layer| layer.name == "Artwork").unwrap();
    assert!(matches!(layer.content, LayerContent::Raster(_)));
    assert_eq!(layer.surface().unwrap().rgba(16, 20), read(doc));

    let replaced = LayerId(replaced["layer"].as_u64().unwrap());
    s.execute("layer.translate", json!({"layer": replaced.0, "dx": -32, "dy": 0})).unwrap();
    let before_filter = read(&s.active().unwrap().doc);
    s.edit("Add base filter", |doc, _| {
        super::filters::add_smart_filter(
            doc,
            replaced,
            SmartFilter { command: "image.adjustments.invert".into(), params: json!({}), blend: BlendMode::Normal, opacity: 1.0, visible: true },
            None,
        )
    })
    .unwrap();
    let after_filter = read(&s.active().unwrap().doc);
    assert!(after_filter[0] > before_filter[0]);
    s.execute("layer.smartFilter.setVisible", json!({"layer": replaced.0, "index": 0, "visible": false})).unwrap();
    assert_eq!(read(&s.active().unwrap().doc), before_filter);
}

#[test]
fn mockup_move_refreshes_reordered_dependencies_and_translates_calibration() {
    fn mockup(doc: &Document, name: &str, base: LayerId) -> Layer {
        let mut sm = SmartObject::new(SmartSource::Linked { path: "unread.png".into() }, Affine::IDENTITY, Some(Surface::new(doc.pixel_format())));
        sm.smart_filters.push(SmartFilter {
            command: "filter.distort.displace".into(),
            params: json!({"__mockupSurface": true, "__mockupBaseLayer": base.0, "horizontal": 8, "vertical": 12}),
            blend: BlendMode::Normal,
            opacity: 1.0,
            visible: true,
        });
        Layer::new(name, LayerContent::Smart(sm))
    }

    let mut doc = Document::new("mockup", Size::new(64, 48), ColorMode::Rgb, SampleType::U8);
    let source = Layer::raster("Base", doc.pixel_format());
    let first = mockup(&doc, "First", source.id);
    let second = mockup(&doc, "Second", first.id);
    let (source_id, first_id, second_id) = (source.id, first.id, second.id);
    doc.layers = vec![source, second, first].into();
    assert_eq!(crate::layer_multi_cmds::affected_mockups(&doc, &[source_id], false), [first_id, second_id]);

    crate::image_cmds::translate_doc(&mut doc, "test", 16, 8).unwrap();
    let sm = super::filters::smart(&doc, first_id).expect("first mockup is a smart object");
    let p = &sm.smart_filters[0].params;
    assert_eq!(mockup::sampling_frame(p, doc.bounds()), Rect::new(16, 8, 80, 56));

    let canvas = doc.bounds();
    let first = doc.layer_mut(first_id).unwrap();
    mockup::scale_calibration(first, canvas, 2.0, 3.0);
    let p = &super::filters::smart(&doc, first_id).unwrap().smart_filters[0].params;
    assert_eq!(mockup::sampling_frame(p, canvas), Rect::new(32, 24, 160, 168));
    assert_eq!(p["horizontal"], 16.0);
    assert_eq!(p["vertical"], 36.0);

    super::filters::smart_mut(&mut doc, first_id).unwrap().smart_filters[0].params["__mockupBaseLayer"] = json!(second_id.0);
    assert!(crate::layer_multi_cmds::validate_mockup_dependencies(&doc, first_id).is_err());
    super::filters::smart_mut(&mut doc, first_id).unwrap().smart_filters[0].visible = false;
    assert!(crate::layer_multi_cmds::validate_mockup_dependencies(&doc, first_id).is_err());
}

#[test]
fn mockup_recalibration_preserves_legacy_maps_and_updates_inactive_depth_maps() {
    let mut doc = Document::new("mockup", Size::new(64, 48), ColorMode::Rgb, SampleType::U8);
    let mut base = Layer::raster("Base", doc.pixel_format());
    let mut depth = Layer::raster("Depth", doc.pixel_format());
    let canvas = doc.bounds();
    base.surface_mut().unwrap().fill_rect(canvas, &[0.5, 0.5, 0.5, 1.0]);
    depth.surface_mut().unwrap().fill_rect(canvas, &[0.0, 0.0, 0.0, 1.0]);
    depth.visible = false;
    let (base_id, depth_id) = (base.id, depth.id);
    let make = |refresh: bool| {
        let surface = Surface::new(doc.pixel_format());
        let mut sm = SmartObject::new(SmartSource::Linked { path: "unavailable.png".into() }, Affine::IDENTITY, Some(surface));
        sm.filters_enabled = false;
        let params = json!({
            "__mockupSurface": true, "__mockupRefreshMap": refresh,
            "__mockupBaseLayer": base_id.0, "__mockupDepthLayer": depth_id.0,
            "__mockupFrame": [0, 0, 64, 48],
        });
        let mut map = photocraft_algo::Image::new(Rect::new(0, 0, 1, 1), 3);
        map.data.fill(0.5);
        sm.smart_filters.push(SmartFilter {
            command: "filter.distort.displace".into(),
            params: photocraft_io::smart_map::displace_embed_map(&params, &map).unwrap(),
            blend: BlendMode::Normal,
            opacity: 1.0,
            visible: true,
        });
        Layer::new("Mockup", LayerContent::Smart(sm))
    };
    let (legacy, live) = (make(false), make(true));
    let (legacy_id, live_id) = (legacy.id, live.id);
    doc.layers = vec![base, depth, legacy, live].into();
    let before = doc.clone();
    doc.layer_mut(depth_id).unwrap().surface_mut().unwrap().fill_rect(Rect::new(28, 0, 64, 48), &[1.0, 1.0, 1.0, 1.0]);

    mockup::refresh_changed_calibration(&before, &mut doc, &crate::jobs::JobCtx::new()).unwrap();

    let params = |doc: &Document, id| super::filters::smart(doc, id).unwrap().smart_filters[0].params.clone();
    assert_eq!(params(&before, legacy_id), params(&doc, legacy_id));
    let map = photocraft_io::smart_map::displace_embedded_map(&params(&doc, live_id)).unwrap();
    assert_eq!(map.rect, Rect::new(0, 0, 64, 48));
    assert!(map.data.iter().any(|&value| (value - 0.5).abs() > 0.1));

    // Enabling the filter makes its unavailable linked source a render failure.
    super::filters::smart_mut(&mut doc, live_id).unwrap().filters_enabled = true;
    let before = doc.clone();
    doc.layer_mut(depth_id).unwrap().surface_mut().unwrap().fill_rect(canvas, &[0.2, 0.2, 0.2, 1.0]);
    let ctx = crate::jobs::JobCtx::new();
    mockup::refresh_changed_calibration(&before, &mut doc, &ctx).unwrap();
    let mut pending = params(&before, live_id);
    pending["__mockupPendingCalibration"] = json!(true);
    assert_eq!(pending, params(&doc, live_id));
    let mut recovered = crate::session();
    recovered.execute("file.new", json!({"width": 64, "height": 48, "mode": "rgb", "depth": 8})).unwrap();
    recovered
        .edit("Pending mockup fixture", |draft, active| {
            draft.layers = doc.layers.clone();
            *active = Some(live_id);
            Ok(())
        })
        .unwrap();
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="12" height="12"><rect width="12" height="12" fill="red"/></svg>"#;
    super::replace_contents_bytes(&mut recovered, live_id, "artwork.svg", svg.to_vec()).unwrap();
    // A regular refresh must also retry, using the new placement, not an empty
    // old cache (which would choose the blue region at the canvas centre).
    let mut ordinary = doc.clone();
    ordinary.layer_mut(base_id).unwrap().surface_mut().unwrap().fill_rect(Rect::new(20, 0, 64, 48), &[0., 0., 1., 1.]);
    let sm = super::filters::smart_mut(&mut ordinary, live_id).unwrap();
    sm.source = SmartSource::Embedded { file_name: "new.svg".into(), bytes: std::sync::Arc::new(svg.to_vec()) };
    sm.smart_filters[0].params["__mockupSegmentation"] = json!(100);
    assert!(super::rendering::refresh(&mut ordinary, live_id).unwrap());
    let fresh = params(&ordinary, live_id);
    assert!(fresh["__mockupPendingCalibration"].is_null());
    assert_eq!(fresh["__mockupSegmentMap"][6 * 64 + 6], 255);
    assert_eq!(fresh["__mockupSegmentMap"][32 * 64 + 32], 0);

    let recovered_params = params(&recovered.active().unwrap().doc, live_id);
    assert!(recovered_params["__mockupPendingCalibration"].is_null());
    let old_map = photocraft_io::smart_map::displace_embedded_map(&pending).unwrap();
    let new_map = photocraft_io::smart_map::displace_embedded_map(&recovered_params).unwrap();
    assert_ne!(old_map.data, new_map.data);
    assert_ne!(before.layer(depth_id).unwrap().surface().unwrap().rgba(0, 0), doc.layer(depth_id).unwrap().surface().unwrap().rgba(0, 0));

    let ctx = crate::jobs::JobCtx::new();
    ctx.cancel_at_check(3);
    assert!(matches!(mockup::refresh_changed_calibration(&before, &mut doc, &ctx), Err(EngineError::Cancelled)));
    assert_eq!(pending, params(&doc, live_id));
}

/// The map has 129 by 96 samples, so pixels lie on the edge of two samples.
#[test]
fn mockup_map_of_a_mirrored_depth_picture_is_mirrored_and_fits_the_map() {
    let rect = Rect::new(0, 0, 385, 286);
    let picture = |alpha: f32| {
        let px = (0..385 * 286)
            .map(|i| {
                let v = if (i % 385_i32 - 192).abs() <= 40 { 1.0 } else { 0.0 };
                [v, v, v, alpha]
            })
            .collect();
        photocraft_compose::Buffer { rect, px }
    };
    let ctx = crate::jobs::JobCtx::new();
    let map = mockup::surface_map(&picture(1.0), true, &ctx).unwrap().unwrap();
    // The steep sides of the ridge move artwork as far as the map can say, to the left and right.
    let ends = map.data.iter().step_by(3).fold([1.0_f32, 0.0], |[low, high], v| [low.min(*v), high.max(*v)]);
    assert_eq!(ends, [0.0, 1.0]);
    let width = map.rect.width() as usize;
    for row in map.data.chunks_exact(width * 3) {
        for x in 0..width {
            let moved = |x: usize| row[x * 3] * 255.0 - 128.0;
            assert!((moved(x) + moved(width - 1 - x)).abs() < 1.01, "column {x}");
        }
    }

    assert!(mockup::surface_map(&picture(0.0), true, &ctx).unwrap().is_none());
    let mut short = picture(1.0);
    short.px.pop();
    assert!(matches!(mockup::surface_map(&short, true, &ctx), Err(error) if !matches!(error, EngineError::Cancelled)));
    // A cancel at the first pixel ends the reading: one check there and one after it.
    let before = ctx.checks();
    ctx.cancel_at_check(1);
    assert!(matches!(mockup::surface_map(&picture(1.0), true, &ctx), Err(EngineError::Cancelled)));
    assert_eq!(ctx.checks() - before, 2);
}

#[test]
fn mockup_with_an_empty_depth_layer_is_refused_and_an_existing_one_keeps_its_map() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 48, "mode": "rgb", "depth": 8})).unwrap();
    let base = s.active().unwrap().active_layer.unwrap();
    let (depth, art) = s
        .edit("Mockup fixture", |doc, _| {
            let fmt = doc.pixel_format();
            let base = doc.layer_mut(base).unwrap();
            base.locks = Default::default();
            base.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 64, 48), &[0.5, 0.5, 0.5, 1.0]);
            let mut depth = Layer::raster("Depth", fmt);
            depth.visible = false;
            let mut art = Layer::raster("Artwork", fmt);
            art.surface_mut().unwrap().fill_rect(Rect::new(8, 12, 24, 28), &[1., 1., 1., 1.]);
            let ids = (depth.id, art.id);
            doc.layers.push(depth);
            doc.layers.push(art);
            Ok(ids)
        })
        .unwrap();
    s.execute("layer.select", json!({"layers": [base.0, depth.0, art.0]})).unwrap();
    let error = s.execute("layer.convertToMockup", json!({})).unwrap_err();
    assert!(error.to_string().contains("depth map has no pixels"), "{error}");
    assert!(s.active().unwrap().doc.layer(art).is_some());

    s.edit("Fill depth", |doc, _| {
        doc.layer_mut(depth).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 32, 48), &[1., 1., 1., 1.]);
        doc.layer_mut(depth).unwrap().surface_mut().unwrap().fill_rect(Rect::new(32, 0, 64, 48), &[0., 0., 0., 1.]);
        Ok(())
    })
    .unwrap();
    let converted = s.execute("layer.convertToMockup", json!({})).unwrap();
    assert_eq!(converted["depthSource"], "layer");
    let mockup = LayerId(converted["layer"].as_u64().unwrap());
    let before = s.active().unwrap().doc.clone();
    let mut doc = before.as_ref().clone();
    let fmt = doc.pixel_format();
    *doc.layer_mut(depth).unwrap().surface_mut().unwrap() = Surface::new(fmt);
    mockup::refresh_changed_calibration(&before, &mut doc, &crate::jobs::JobCtx::new()).unwrap();
    let params = |doc: &Document| super::filters::smart(doc, mockup).unwrap().smart_filters[0].params.clone();
    assert_eq!(params(&before), params(&doc));
}

#[test]
fn mockup_recalibrates_when_its_base_uses_global_light() {
    let mut doc = Document::new("mockup", Size::new(64, 48), ColorMode::Rgb, SampleType::U8);
    let mut base = Layer::raster("Base", doc.pixel_format());
    base.surface_mut().unwrap().fill_rect(Rect::new(8, 8, 42, 34), &[0.8, 0.8, 0.8, 1.0]);
    base.effects.enabled = true;
    base.effects.items.push(photocraft_doc::Effect::default_drop_shadow());
    let mut sm = SmartObject::new(SmartSource::Linked { path: "unavailable.png".into() }, Affine::IDENTITY, Some(Surface::new(doc.pixel_format())));
    sm.filters_enabled = false;
    let params = json!({"__mockupSurface": true, "__mockupRefreshMap": true, "__mockupBaseLayer": base.id.0});
    sm.smart_filters.push(SmartFilter { params, command: "filter.distort.displace".into(), blend: BlendMode::Normal, opacity: 1.0, visible: true });
    let artwork = Layer::new("Mockup", LayerContent::Smart(sm));
    let id = artwork.id;
    doc.layers = vec![base, artwork].into();
    let before = doc.clone();
    let ctx = crate::jobs::JobCtx::new();
    doc.global_light.angle += 90.0;
    mockup::refresh_changed_calibration(&before, &mut doc, &ctx).unwrap();
    let params = &super::filters::smart(&doc, id).unwrap().smart_filters[0].params;
    let first = photocraft_io::smart_map::displace_embedded_map(params).unwrap();
    let before = doc.clone();
    doc.global_light.angle += 90.0;
    mockup::refresh_changed_calibration(&before, &mut doc, &ctx).unwrap();
    let params = &super::filters::smart(&doc, id).unwrap().smart_filters[0].params;
    let second = photocraft_io::smart_map::displace_embedded_map(params).unwrap();
    assert_ne!(first.data, second.data);
}

#[test]
fn displace_requests_cannot_create_or_replace_mockup_inputs() {
    let incoming = json!({"__mockupSurface": true, "__mockupBaseLayer": 1});
    let settings = json!({"__mockupDepth": 40});
    assert!(mockup::validate_filter_edit(&Value::Null, &incoming, false).is_err());
    assert!(mockup::validate_filter_edit(&incoming, &json!({"__mockupBaseLayer": 2}), false).is_err());
    assert!(mockup::validate_filter_edit(&incoming, &settings, true).is_err());
    assert!(mockup::validate_filter_edit(&incoming, &Value::Null, false).is_err());
    assert!(mockup::validate_filter_edit(&incoming, &settings, false).is_ok());
}

/// #26100: Mockup Settings steps recorded before #25509 include retired `__mockupMode` and
/// `__mockupPerspective` keys; replaying them still applies adjustable settings without writing
/// dead keys or touching calibration, while reserved keys and non-mockup Displace filters stay
/// refused.
#[test]
fn legacy_mockup_settings_steps_replay_without_mutating_calibration() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": W, "height": H, "mode": "rgb", "depth": 8})).unwrap();
    let base = s.active().unwrap().active_layer.unwrap();
    let art = s
        .edit("Mockup fixture", |doc, _| {
            let fmt = doc.pixel_format();
            let base = doc.layer_mut(base).unwrap();
            base.locks = Default::default();
            base.surface_mut().unwrap().fill_rect(Rect::new(0, 0, W, H), &[0.4, 0.4, 0.4, 1.]);
            let mut art = Layer::raster("Artwork", fmt);
            art.surface_mut().unwrap().fill_rect(Rect::new(8, 12, 24, 28), &[1., 0., 0., 1.]);
            let id = art.id;
            doc.layers.push(art);
            Ok(id)
        })
        .unwrap();
    s.execute("layer.select", json!({"layers": [base.0, art.0]})).unwrap();
    let converted = s.execute("layer.convertToMockup", json!({})).unwrap();
    let mockup = LayerId(converted["layer"].as_u64().unwrap());
    let read_params = |s: &Session| super::filters::smart(&s.active().unwrap().doc, mockup).unwrap().smart_filters[0].params.clone();
    let before = read_params(&s);

    // Pre-#25509 fabric and architecture Mockup Settings steps replay cleanly.
    s.execute(
        "layer.smartFilter.setParams",
        json!({
            "layer": mockup.0,
            "index": 0,
            "params": {
                "__mockupMode": "fabric",
                "__mockupPerspective": 0,
                "__mockupDepth": 35,
                "__mockupLighting": 40,
                "__mockupTexture": 25,
            }
        }),
    )
    .expect("legacy fabric Mockup Settings step replays");
    let after = read_params(&s);
    assert_eq!((&after["__mockupDepth"], &after["__mockupLighting"], &after["__mockupTexture"]), (&json!(35), &json!(40), &json!(25)));
    assert!(after.get("__mockupMode").is_none(), "retired __mockupMode is not persisted");
    assert!(after.get("__mockupPerspective").is_none(), "retired __mockupPerspective is not persisted");
    for key in ["__mockupSurface", "__mockupBaseLayer", "__mockupFrame", "__mockupDepthSource", "__mockupSegmentMap"] {
        assert_eq!(after[key], before[key], "calibration key {key} is unchanged");
    }

    s.execute(
        "layer.smartFilter.setParams",
        json!({
            "layer": mockup.0,
            "index": 0,
            "params": {"__mockupMode": "architecture", "__mockupPerspective": 100, "__mockupDepth": 20}
        }),
    )
    .expect("legacy architecture Mockup Settings step replays");
    let after = read_params(&s);
    assert_eq!(after["__mockupDepth"], json!(20));
    assert!(after.get("__mockupMode").is_none());
    assert!(after.get("__mockupPerspective").is_none());

    // Reserved calibration/input keys stay rejected even alongside legacy keys, and non-mockup
    // Displace filters still refuse legacy keys.
    for bad in [
        json!({"__mockupMode": "fabric", "__mockupBaseLayer": 99}),
        json!({"__mockupPerspective": 0, "__mockupFrame": [0, 0, 1, 1]}),
        json!({"__mockupMode": "fabric", "__mockupUnknown": 1}),
    ] {
        let err = s.execute("layer.smartFilter.setParams", json!({"layer": mockup.0, "index": 0, "params": bad})).unwrap_err().to_string();
        assert!(err.contains("Convert to Mockup"), "reserved edit rejected: {err}");
    }
    let legacy_only = json!({"__mockupMode": "fabric", "__mockupPerspective": 0});
    assert!(mockup::validate_filter_edit(&Value::Null, &legacy_only, false).is_err(), "non-mockup Displace refuses legacy keys");
    assert!(mockup::validate_filter_edit(&before, &legacy_only, true).is_err(), "replace=true on a mockup stays refused");
}

const DEPTHS: [u64; 3] = [8, 16, 32];
const W: i32 = 64;
const H: i32 = 48;

/// A placed PNG's committed pixels retain the requested sampler on a source re-render.
#[test]
fn smart_object_nearest_transform_keeps_the_png_edge_sharp() {
    let pixels: Vec<u8> = (0..8).flat_map(|_| (0..8).flat_map(|x| [if x < 4 { 0 } else { 255 }; 3])).collect();
    let image = photocraft_codecs::Image::from_u8(8, 8, photocraft_codecs::ChannelLayout::Rgb, pixels).unwrap();
    let png = photocraft_codecs::encode(&image, photocraft_codecs::Format::Png, &Default::default()).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("edge.png");
    std::fs::write(&path, &png).unwrap();
    let xs = [26, 29, 30, 31, 32, 33, 34, 37];
    let hard = [0., 0., 0., 0., 1., 1., 1., 1.];

    for (label, command, smart, interpolation) in [
        ("raster control", "file.placeEmbedded", false, "nearest"),
        ("embedded", "file.placeEmbedded", true, "nearest"),
        ("bicubic control", "file.placeEmbedded", true, "bicubic"),
        ("linked", "file.placeLinked", true, "nearest"),
    ] {
        let mut s = crate::session();
        // The preference is what a smart object is drawn with; the raster control follows the named method.
        s.edit_prefs(|p| {
            p.general.image_interpolation = if interpolation == "nearest" { crate::prefs::Interpolation::Nearest } else { crate::prefs::Interpolation::Bicubic }
        });
        s.execute("file.new", json!({"width": W, "height": H, "mode": "rgb", "depth": 8})).unwrap();
        let mut place = json!({"path": path, "scale": 100, "center": [32, 24]});
        if command == "file.placeEmbedded" {
            place["smartObject"] = json!(smart);
        }
        let placed = s.execute(command, place).unwrap();
        assert_eq!(placed["smartObject"], smart, "{label}: layer type");
        s.execute("edit.transform", json!({"scaleX": 400, "scaleY": 400, "interpolation": interpolation})).unwrap();
        let result = xs.map(|x| s.execute("document.pixel", json!({"x": x, "y": 24})).unwrap()[0].as_f64().unwrap());
        if interpolation == "bicubic" {
            assert_eq!(active_smart(&s).interpolation, None, "a transform sets no method of the object's own");
            assert!(result[3] > 0. && result[3] < result[4] && result[4] < 1., "{label}: {result:?}");
            continue;
        }
        assert_eq!(result, hard, "{label}: transform edge");
        if smart {
            let state = s.active().unwrap();
            let id = state.active_layer.unwrap();
            let saved = photocraft_format::save_to_bytes(&state.doc, &Default::default()).unwrap();
            let mut reopened = photocraft_format::load_from_bytes(&saved).unwrap();
            assert!(refresh(&mut reopened, id).unwrap(), "{label}: source re-render");
            let layer = reopened.layer(id).unwrap().surface().unwrap();
            assert_eq!(xs.map(|x| layer.rgba(x, 24)[0]), hard.map(|v| v as f32), "{label}: reopen and refresh edge");
        }
        if command == "file.placeLinked" {
            std::fs::remove_file(&path).unwrap();
            // The missing link forces a warp of the saved appearance, which must use the placement's Nearest sampler.
            s.execute("edit.transform", json!({"scaleX": 200, "scaleY": 200})).unwrap();
            let result = xs.map(|x| s.execute("document.pixel", json!({"x": x, "y": 24})).unwrap()[0].as_f64().unwrap());
            assert_eq!(result, hard, "missing linked source keeps the edge sharp");
        }
    }
}

/// A partial filter strength keeps the source alpha and interpolates the filtered coverage, at every sample depth.
#[test]
fn filter_strength_preserves_alpha_and_interpolates_changed_coverage() {
    for sample in photocraft_color::SampleType::ALL {
        let fmt = PixelFormat { mode: photocraft_color::ColorMode::Rgb, sample, alpha: true };
        let mut base = Surface::new(fmt);
        let mut filtered = Surface::new(fmt);
        base.fill_rect(Rect::new(0, 0, 1, 1), &[0.2, 0.4, 0.6, 0.5]);
        filtered.fill_rect(Rect::new(0, 0, 1, 1), &[0.8, 0.6, 0.4, 0.5]);
        let before = base.pixel(0, 0);
        let after = filtered.pixel(0, 0);
        let tolerance = match sample {
            photocraft_color::SampleType::U8 => 1.0 / 255.0,
            photocraft_color::SampleType::U16 => 1.0 / 65535.0,
            photocraft_color::SampleType::F32 => 1e-6,
        };
        for opacity in [0.0, 0.01, 0.5, 1.0] {
            for mode in [BlendMode::Normal, BlendMode::Multiply, BlendMode::Screen, BlendMode::Luminosity] {
                let mixed = blend_surfaces(&base, &filtered, mode, opacity).pixel(0, 0);
                assert!((mixed[3] - before[3]).abs() <= tolerance);
                if mode == BlendMode::Normal {
                    for c in 0..3 {
                        assert!((mixed[c] - (before[c] + (after[c] - before[c]) * opacity)).abs() <= tolerance);
                    }
                }
            }
        }
        filtered.fill_rect(Rect::new(0, 0, 1, 1), &[0.8, 0.6, 0.4, 0.0]);
        let mixed = blend_surfaces(&base, &filtered, BlendMode::Normal, 0.5).pixel(0, 0);
        assert!((mixed[3] - before[3] * 0.5).abs() <= tolerance);
        for c in 0..3 {
            assert!((mixed[c] - before[c]).abs() <= tolerance);
        }
    }
}

/// Blending a filter result in Screen, Multiply or Luminosity keeps source-over coverage where the filter changed alpha.
#[test]
fn non_normal_coverage_changes_retain_source_over_semantics() {
    for sample in photocraft_color::SampleType::ALL {
        let fmt = PixelFormat { mode: photocraft_color::ColorMode::Rgb, sample, alpha: true };
        let mut base = Surface::new(fmt);
        let mut filtered = Surface::new(fmt);
        // Input-only, output-only, opaque input with blurred output, and a
        // translucent pixel whose alpha happens to be unchanged by this filter.
        for (x, (ba, ta)) in [(0.5, 0.0), (0.0, 0.5), (1.0, 0.25), (0.5, 0.5)].into_iter().enumerate() {
            let x = x as i32;
            base.fill_rect(Rect::new(x, 0, 1, 1), &[0.2, 0.4, 0.6, ba]);
            filtered.fill_rect(Rect::new(x, 0, 1, 1), &[0.8, 0.6, 0.4, ta]);
        }
        for mode in [BlendMode::Screen, BlendMode::Multiply, BlendMode::Luminosity] {
            for opacity in [0.0, 0.01, 0.5, 1.0] {
                let mixed = blend_surfaces(&base, &filtered, mode, opacity);
                for x in 0..4 {
                    if opacity == 0.0 {
                        assert_eq!(mixed.pixel(x, 0), base.pixel(x, 0));
                        continue;
                    }
                    let b = photocraft_raster::to_rgba(&fmt, &base.pixel(x, 0));
                    let t = photocraft_raster::to_rgba(&fmt, &filtered.pixel(x, 0));
                    let expected = photocraft_color::blend::composite(mode, b, t, opacity);
                    let mut reference = Surface::new(fmt);
                    reference.fill_rect(Rect::new(x, 0, 1, 1), &expected);
                    assert_eq!(mixed.pixel(x, 0), reference.pixel(x, 0), "{sample:?} {mode:?} {opacity} x={x}");
                }
            }
        }
    }
}

/// A `depth`-bit document with one empty layer.
fn session(depth: u64) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": W, "height": H, "depth": depth})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s
}

/// Paints a textured block on the active layer, partly outside the canvas (top-left), so
/// conversion has to keep off-canvas pixels and crop/translate correctly.
fn paint(s: &mut Session) {
    s.edit("setup", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let r = Rect::new(-6, 5, 40, 38);
        let mut data = Vec::new();
        for y in r.y0..r.y1 {
            for x in r.x0..r.x1 {
                let v = ((x * 7 + y * 13) % 23) as f32 / 22.0;
                let a = if (x + y) % 5 == 0 { 0.5 } else { 1.0 };
                data.extend(photocraft_raster::from_rgba(&fmt, [v, 1.0 - v, ((x * y) % 7) as f32 / 6.0, a]));
            }
        }
        surf.write_region(r, &data);
        Ok(())
    })
    .unwrap();
}

fn flat(s: &Session) -> Vec<[f32; 4]> {
    photocraft_compose::flatten(&s.active().unwrap().doc).into_px()
}

fn max_diff(a: &[[f32; 4]], b: &[[f32; 4]]) -> f32 {
    a.iter().zip(b).flat_map(|(p, q)| (0..4).map(move |c| (p[c] - q[c]).abs())).fold(0.0, f32::max)
}

fn mean_diff(a: &[[f32; 4]], b: &[[f32; 4]]) -> f32 {
    let sum: f32 = a.iter().zip(b).map(|(p, q)| (0..4).map(|c| (p[c] - q[c]).abs()).sum::<f32>()).sum();
    sum / (a.len() * 4) as f32
}

fn active_smart(s: &Session) -> SmartObject {
    let d = s.active().unwrap();
    match &d.doc.layer(d.active_layer.unwrap()).unwrap().content {
        LayerContent::Smart(sm) => sm.clone(),
        other => panic!("not smart: {}", other.kind_name()),
    }
}

fn convert(s: &mut Session) -> u64 {
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap()
}

#[test]
fn conversion_is_pixel_identical_at_every_depth() {
    for depth in DEPTHS {
        let mut s = session(depth);
        paint(&mut s);
        let id = s.active().unwrap().active_layer.unwrap();
        s.edit("opacity", |doc, _| {
            doc.layer_mut(id).unwrap().opacity = 0.6;
            Ok(())
        })
        .unwrap();
        let before = flat(&s);
        convert(&mut s);
        // Opacity now lives inside the contents (#18463); Normal at 60 % inside vs outside can
        // differ by a channel quantum when the stack applies opacity at a different stage.
        assert!(max_diff(&flat(&s), &before) <= 1.0 / 255.0 + 1e-6, "depth {depth}");
        let d = s.active().unwrap();
        let l = d.doc.layer(d.active_layer.unwrap()).unwrap();
        assert!((l.opacity - 1.0).abs() < 1e-6, "smart object opacity is 100 % (#18463)");
        let sm = active_smart(&s);
        let SmartSource::Embedded { file_name, bytes } = &sm.source else { panic!() };
        assert!(file_name.ends_with(".pcraft"));
        // The nested document is cropped to the content, including the off-canvas part.
        let inner = decode_source(file_name, bytes).unwrap();
        assert!((inner.layers[0].opacity - 0.6).abs() < 1e-6, "contents keep the layer's opacity (#18463)");
        assert_eq!((inner.size.width, inner.size.height), (46, 33));
        assert_eq!(inner.depth, d.doc.depth);
        assert_eq!(sm.transform, Affine::translate(-6.0, 5.0));
        // Re-rendering from the source reproduces the conversion cache exactly.
        let rendered = render(&d.doc, &sm).unwrap().unwrap();
        let b = Rect::new(-6, 5, 40, 38);
        assert_eq!(rendered.read_region(b), sm.cache.as_ref().unwrap().read_region(b), "depth {depth}");
        s.undo();
        assert_eq!(flat(&s), before);
    }
}

#[test]
fn masked_layer_and_group_convert_within_rounding() {
    let mut s = session(8);
    paint(&mut s);
    s.edit("mask", |doc, active| {
        let l = doc.layer_mut(active.unwrap()).unwrap();
        let mut m = LayerMask::reveal_all();
        m.surface.fill_rect(Rect::new(0, 0, 20, 20), &[0.3]);
        l.mask = Some(m);
        Ok(())
    })
    .unwrap();
    let before = flat(&s);
    convert(&mut s);
    assert!(max_diff(&flat(&s), &before) <= 1.0 / 255.0 + 1e-6);
    // A group converts too (its children move into the nested document).
    s.execute("layer.new.layer", json!({})).unwrap();
    paint(&mut s);
    s.execute("layer.groupLayers", json!({})).unwrap();
    let before = flat(&s);
    convert(&mut s);
    assert!(max_diff(&flat(&s), &before) <= 1.0 / 255.0 + 1e-6);
}

#[test]
fn pattern_fill_converts_to_editable_smart_object_without_losing_its_pattern() {
    let mut s = session(8);
    s.execute("layer.newFillLayer.pattern", json!({"pattern": "Bricks"})).unwrap();
    let before = flat(&s);
    let pattern_id = s.active().unwrap().doc.patterns[0].id.clone();
    assert!(before.iter().any(|p| p[3] > 0.0), "the pattern fill is visible");

    convert(&mut s);
    assert!(max_diff(&flat(&s), &before) < 1e-6, "conversion keeps every pattern pixel");
    let sm = active_smart(&s);
    let SmartSource::Embedded { file_name, bytes } = &sm.source else { panic!("not embedded") };
    let inner = decode_source(file_name, bytes).unwrap();
    assert!(inner.patterns.iter().any(|p| p.id == pattern_id), "the embedded source keeps the pattern resource");

    // The smart object's source remains live after opening and editing its contents.
    let child = s.execute("layer.smartObjects.editContents", json!({})).unwrap()["document"].as_u64().unwrap() as usize;
    assert_eq!(s.active_index(), Some(child));
    assert!(s.active().unwrap().doc.patterns.iter().any(|p| p.id == pattern_id));
    s.set_active(0);
    assert!(max_diff(&flat(&s), &before) < 1e-6);
    s.undo();
    assert!(max_diff(&flat(&s), &before) < 1e-6);
}

#[test]
fn off_canvas_patterns_keep_their_frame_and_smart_pixels() {
    for stroke in [false, true] {
        let mut s = session(8);
        s.execute("layer.newFillLayer.pattern", json!({"pattern": "Bricks"})).unwrap();
        let st = s.active().unwrap();
        let LayerContent::Fill(paint) = st.doc.layer(st.active_layer.unwrap()).unwrap().content.clone() else { panic!("pattern") };
        s.execute(
            "shape.create",
            json!({"kind":"rect", "rect":[10,8,40,24], "fill":"#e53532",
            "stroke":{"width":4,"align":"inside","color":"#e53532"}}),
        )
        .unwrap();
        s.edit("pattern shape", |doc, active| {
            let id = active.unwrap();
            let LayerContent::Shape(mut sh) = doc.layer(id).unwrap().content.clone() else { panic!("shape") };
            if stroke {
                sh.fill = None;
                sh.stroke.as_mut().unwrap().paint = paint.clone();
            } else {
                sh.fill = Some(paint.clone());
                sh.stroke = None;
            }
            sh.cache = Some(photocraft_compose::shape_paint::render_shape(doc, &sh, doc.pixel_format(), doc.bounds()));
            doc.layer_mut(id).unwrap().content = LayerContent::Shape(sh);
            Ok(())
        })
        .unwrap();
        s.execute("layer.translate", json!({"dx":-20,"dy":0})).unwrap();
        let st = s.active().unwrap();
        let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
        let frame = crate::transform_cmds::whole_layer_bounds(&st.doc, layer);
        assert_eq!(frame, Rect::new(-10, 8, 30, 32), "stroke={stroke}");
        convert(&mut s);
        let sm = active_smart(&s);
        assert_eq!(sm.cache.as_ref().unwrap().content_bounds(), frame, "stroke={stroke}");
    }
}

#[test]
fn off_canvas_shapes_survive_conversion_and_move_back() {
    let shape = json!({"kind": "rect", "rect": [10, 8, 40, 24], "fill": "#e53532"});
    let outline = json!({
        "kind": "rect", "rect": [10, 8, 40, 24], "fill": [0.0, 0.0, 0.0, 0.0],
        "stroke": {"width": 4, "align": "outside", "color": "#e53532"},
    });
    let ellipse = json!({"kind": "ellipse", "rect": [10, 8, 40, 24], "fill": "#e53532"});
    for (params, dx, dy, group, fill) in [
        (shape.clone(), 30, 0, false, 1.0),
        (shape.clone(), -30, 0, false, 1.0),
        (shape.clone(), 0, 30, false, 1.0),
        (shape, 70, 0, false, 1.0),
        (outline.clone(), -30, 0, false, 1.0),
        (outline, -30, 0, false, 0.5),
        (ellipse, 30, 0, true, 1.0),
    ] {
        let mut s = session(8);
        s.execute("shape.create", params).unwrap();
        s.execute("layer.setProps", json!({"fill": fill})).unwrap();
        if group {
            s.execute("layer.groupLayers", json!({})).unwrap();
        }
        // Convert the same layer fully inside the canvas as the pixel reference.
        convert(&mut s);
        let expected = flat(&s);
        assert!(s.undo());
        s.execute("layer.translate", json!({"dx": dx, "dy": dy})).unwrap();
        convert(&mut s);
        let embedded = active_smart(&s);
        let SmartSource::Embedded { file_name, bytes } = &embedded.source else { panic!("expected an embedded source") };
        let inner = decode_source(file_name, bytes).unwrap();
        assert!(inner.walk().into_iter().any(|(_, _, layer)| matches!(layer.content, LayerContent::Shape(_))));
        let cache = embedded.cache.as_ref().unwrap();
        let bounds = cache.content_bounds();
        assert_eq!(inner.size, bounds.size(), "the embedded canvas covers the rendered extent");
        let rebuilt = photocraft_compose::render(&inner, inner.bounds());
        let placed = photocraft_compose::surface_to_buffer(cache, bounds);
        assert!(max_diff(&rebuilt.px, &placed.px) <= 1.0 / 255.0, "embedded contents render at the same extent");
        s.execute("layer.translate", json!({"dx": -dx, "dy": -dy})).unwrap();
        assert_eq!(max_diff(&flat(&s), &expected), 0.0, "shape at ({dx}, {dy}), grouped: {group}");
    }
}

#[test]
fn hidden_fill_or_group_does_not_expand_the_smart_object_render() {
    for hide_group in [false, true] {
        let mut s = session(8);
        paint(&mut s);
        let painted = s.active().unwrap().active_layer.unwrap();
        let expected = flat(&s);
        // Including this mask in the render would exceed the dense allocation limit.
        let path = json!({"subpaths": [{"closed": true, "knots": [[24000, 24000], [24010, 24000], [24010, 24010], [24000, 24010]]}]});
        s.execute("layer.newFillLayer.solidColor", json!({"color": "#e53532", "path": path})).unwrap();
        if hide_group {
            s.execute("layer.groupLayers", json!({})).unwrap();
        }
        let hidden = s.active().unwrap().active_layer.unwrap();
        s.execute("layer.setProps", json!({"layer": hidden.0, "visible": false})).unwrap();
        crate::layer_multi_cmds::set_selection(&mut s, vec![painted, hidden], Some(hidden), None).unwrap();
        convert(&mut s);
        assert_eq!(max_diff(&flat(&s), &expected), 0.0);
        let embedded = active_smart(&s);
        let SmartSource::Embedded { file_name, bytes } = &embedded.source else { panic!("expected an embedded source") };
        let inner = decode_source(file_name, bytes).unwrap();
        assert!(!inner.layer(hidden).unwrap().visible);
        assert!(inner.walk().into_iter().any(|(_, _, layer)| matches!(layer.content, LayerContent::Fill(_)) && layer.vector_mask.is_some()));
    }
}

#[test]
fn off_canvas_solid_fill_vector_mask_survives_conversion() {
    let mut s = session(8);
    let path = json!({"subpaths": [{"closed": true, "knots": [[10, 8], [50, 8], [50, 32], [10, 32]]}]});
    s.execute("layer.newFillLayer.solidColor", json!({"color": "#e53532", "path": path})).unwrap();
    convert(&mut s);
    let expected = flat(&s);
    assert!(s.undo());
    s.execute("layer.translate", json!({"dx": 30, "dy": 0})).unwrap();
    convert(&mut s);
    s.execute("layer.translate", json!({"dx": -30, "dy": 0})).unwrap();
    assert_eq!(max_diff(&flat(&s), &expected), 0.0);
}

/// A gradient or pattern Fill layer is laid out from the canvas: contents grown past it would stretch
/// the gradient or move the pattern once they render again, so they stay on the canvas.
#[test]
fn canvas_laid_fills_keep_their_layout_in_the_converted_contents() {
    let path = json!({"subpaths": [{"closed": true, "knots": [[32, 8], [96, 8], [96, 40], [32, 40]]}]});
    let gradient = json!({"from": "#000000", "to": "#ffffff", "angle": 0});
    let mut masked = gradient.clone();
    masked["path"] = path;
    for (fill, params, shape_at, group) in [
        ("layer.newFillLayer.gradient", masked, None, false),
        ("layer.newFillLayer.gradient", gradient.clone(), Some([44, 8]), false),
        ("layer.newFillLayer.gradient", gradient, Some([44, 8]), true),
        ("layer.newFillLayer.pattern", json!({"pattern": "Bricks"}), Some([-13, -7]), false),
    ] {
        let mut s = session(8);
        s.execute(fill, params).unwrap();
        if group {
            s.execute("layer.groupLayers", json!({})).unwrap();
        }
        let below = s.active().unwrap().active_layer.unwrap();
        if let Some([x, y]) = shape_at {
            s.execute("shape.create", json!({"kind": "rect", "rect": [x, y, 40, 24], "fill": "#e53532"})).unwrap();
            let shape = s.active().unwrap().active_layer.unwrap();
            assert_ne!(shape, below);
            crate::layer_multi_cmds::set_selection(&mut s, vec![below, shape], Some(shape), None).unwrap();
        }
        let before = flat(&s);
        convert(&mut s);
        let case = format!("{fill}, shape at {shape_at:?}, grouped: {group}");
        assert!(max_diff(&flat(&s), &before) <= 1.0 / 255.0 + 1e-6, "the picture is unchanged: {case}");
        let sm = active_smart(&s);
        let SmartSource::Embedded { file_name, bytes } = &sm.source else { panic!("not embedded") };
        let inner = decode_source(file_name, bytes).unwrap();
        let cache = sm.cache.as_ref().unwrap();
        let bounds = cache.content_bounds();
        assert_eq!(inner.size, bounds.size(), "{case}");
        let cold = photocraft_compose::render(&inner, inner.bounds());
        let placed = photocraft_compose::surface_to_buffer(cache, bounds);
        assert!(max_diff(&cold.px, &placed.px) <= 1.0 / 255.0 + 1e-6, "the contents render as they were converted: {case}");
    }
}

/// A fill whose mask reaches far past the canvas, further than the dense budget holds, still converts:
/// the contents are clipped at the canvas as before instead of the conversion being refused.
#[test]
fn a_fill_mask_too_large_to_keep_off_canvas_still_converts_clipped() {
    let mut s = session(8);
    let path = json!({"subpaths": [{"closed": true, "knots": [[-5000, -5000], [35000, -5000], [35000, 25000], [-5000, 25000]]}]});
    s.execute("layer.newFillLayer.solidColor", json!({"color": "#e53532", "path": path})).unwrap();
    let expected = flat(&s);
    convert(&mut s);
    assert_eq!(max_diff(&flat(&s), &expected), 0.0, "the picture is unchanged");
    let doc = &s.active().unwrap().doc;
    let size = doc.size;
    let cache = active_smart(&s).cache.as_ref().unwrap().content_bounds();
    assert!(cache.width() <= size.width && cache.height() <= size.height, "clipped at the canvas: {cache:?}");
}

#[test]
fn empty_layer_cannot_be_converted() {
    let mut s = session(8);
    assert!(s.execute("layer.smartObjects.convertToSmartObject", json!({})).is_err());
}

/// The reference keeps Convert to Smart Object live on a smart object and nests it in a new one (#18485).
#[test]
fn convert_to_smart_object_nests_a_layer_that_is_already_smart() {
    let mut s = session(8);
    paint(&mut s);
    let inner = LayerId(convert(&mut s));
    assert!(s.is_enabled("layer.smartObjects.convertToSmartObject"));
    let outer = LayerId(convert(&mut s));
    assert_ne!(outer, inner, "a new smart object wraps the old one");
    let doc = &s.active().unwrap().doc;
    assert!(doc.layer(inner).is_none(), "the old smart object moved inside");
    assert!(matches!(doc.layer(outer).unwrap().content, LayerContent::Smart(_)), "the result is a smart object");
    let (name, bytes) = contents_of(doc, outer).unwrap();
    let nested = decode_source(&name, &bytes).unwrap();
    assert!(matches!(nested.layers.as_slice(), [only] if matches!(only.content, LayerContent::Smart(_))), "the contents hold the old smart object");
}

/// Nesting a smart object whose contents are open would leave that document nothing to save into: refused.
#[test]
fn convert_to_smart_object_refuses_to_nest_a_smart_object_with_open_contents() {
    let mut s = session(8);
    paint(&mut s);
    let inner = LayerId(convert(&mut s));
    let child = s.execute("layer.smartObjects.editContents", json!({})).unwrap()["document"].as_u64().unwrap() as usize;
    s.set_active(0);
    let steps = s.active().unwrap().history.entries().len();
    let err = s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap_err().to_string();
    assert!(err.contains(SMART_CONTENTS_OPEN), "{err}");
    assert!(s.active().unwrap().doc.layer(inner).is_some(), "the smart object stays where it was");
    assert_eq!(s.active().unwrap().history.entries().len(), steps, "no history step");
    assert!(commit_child(&mut s, child).unwrap().is_some(), "the open contents still save into it");
}

#[test]
fn convert_to_smart_object_stays_enabled_for_a_selection_that_includes_a_smart_object() {
    let mut s = session(8);
    paint(&mut s);
    let smart_id = LayerId(convert(&mut s));
    s.execute("layer.new.layer", json!({})).unwrap();
    let other_id = s.active().unwrap().active_layer.unwrap();
    crate::layer_multi_cmds::set_selection(&mut s, vec![smart_id, other_id], Some(other_id), None).unwrap();
    assert!(s.is_enabled("layer.smartObjects.convertToSmartObject"));
}

#[test]
fn smart_filters_are_re_editable() {
    for depth in [8, 16] {
        let mut s = session(depth);
        paint(&mut s);
        let original = flat(&s);
        s.execute("filter.convertForSmartFilters", json!({})).unwrap();
        assert!(!s.is_enabled("filter.convertForSmartFilters"), "already smart");
        s.execute("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
        let r2 = flat(&s);
        assert!(max_diff(&r2, &original) > 0.05);
        let sm = active_smart(&s);
        assert_eq!(sm.smart_filters.len(), 1);
        let SmartSource::Embedded { bytes, .. } = &sm.source else { panic!() };
        // Change the radius: the result comes from the source, not from the blurred pixels.
        s.execute("layer.smartFilter.setParams", json!({"index": 0, "params": {"radius": 6}})).unwrap();
        let r6 = flat(&s);
        assert!(max_diff(&r6, &r2) > 0.01);
        s.execute("layer.smartFilter.setParams", json!({"params": {"radius": 2}})).unwrap();
        assert!(max_diff(&flat(&s), &r2) < 1e-6, "same params, same pixels");
        // Hiding the filter shows the original exactly.
        s.execute("layer.smartFilter.setVisible", json!({"index": 0})).unwrap();
        assert_eq!(flat(&s), original);
        assert!(!active_smart(&s).smart_filters[0].visible);
        s.undo();
        assert!(max_diff(&flat(&s), &r2) < 1e-6);
        s.redo();
        assert_eq!(flat(&s), original);
        // All of that decoded the contents at most once (the conversion seeded the cache).
        assert!(source_decode_count(bytes, s.active().unwrap().doc.pixel_format()) <= 1);
    }
}

#[test]
fn filter_stack_order_blend_disable_and_clear() {
    let mut s = session(8);
    paint(&mut s);
    let original = flat(&s);
    convert(&mut s);
    s.execute("filter.other.offset", json!({"horizontal": 5, "undefinedAreas": "transparent"})).unwrap();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 3})).unwrap();
    let ab = flat(&s);
    s.execute("layer.smartFilter.move", json!({"index": 1, "to": 0})).unwrap();
    assert_eq!(active_smart(&s).smart_filters[0].command, "filter.blur.gaussianBlur");
    assert!(max_diff(&flat(&s), &ab) > 1e-3, "order matters");
    s.undo();
    assert_eq!(flat(&s), ab);
    // 0 % opacity on both filters = original.
    s.execute("layer.smartFilter.blendingOptions", json!({"index": 0, "opacity": 0})).unwrap();
    s.execute("layer.smartFilter.blendingOptions", json!({"index": 1, "opacity": 0, "blend": "multiply"})).unwrap();
    assert!(max_diff(&flat(&s), &original) < 1e-6);
    assert_eq!(active_smart(&s).smart_filters[1].blend, BlendMode::Multiply);
    assert!(s.execute("layer.smartFilter.blendingOptions", json!({"blend": "nope"})).is_err());
    s.undo();
    s.undo();
    s.execute("layer.smartFilter.disableSmartFilters", json!({})).unwrap();
    assert_eq!(flat(&s), original);
    assert!(!active_smart(&s).filters_enabled);
    s.execute("layer.smartFilter.disableSmartFilters", json!({})).unwrap();
    assert_eq!(flat(&s), ab);
    s.execute("layer.smartFilter.delete", json!({"index": 0})).unwrap();
    assert_eq!(active_smart(&s).smart_filters.len(), 1);
    assert!(s.execute("layer.smartFilter.delete", json!({"index": 5})).is_err());
    s.execute("layer.smartFilter.clearSmartFilters", json!({})).unwrap();
    assert_eq!(flat(&s), original);
    assert!(!s.is_enabled("layer.smartFilter.clearSmartFilters"));
}

/// Issue #466: an explicit `layer` target is checked instead of the active layer, which stays
/// active; without one the commands still follow the active layer (menus).
#[test]
fn smart_filter_commands_check_an_explicit_layer_target() {
    let mut s = session(8);
    paint(&mut s);
    let so = convert(&mut s);
    s.execute("filter.sharpen.smartSharpen", json!({"amount": 65, "radius": 1})).unwrap();
    let curves = s.execute("layer.newAdjustmentLayer.curves", json!({"points": [[0, 0], [255, 255]]})).unwrap()["layer"].as_u64().unwrap();
    let active = |s: &Session| s.active().unwrap().active_layer.unwrap().0;
    assert_eq!(active(&s), curves);
    let filter = |s: &Session| match &s.active().unwrap().doc.layer(LayerId(so)).unwrap().content {
        LayerContent::Smart(sm) => sm.smart_filters[0].clone(),
        other => panic!("not smart: {}", other.kind_name()),
    };
    // No target: the active Curves layer decides, as the menu shows.
    assert!(!s.is_enabled("layer.smartFilter.setParams"));
    assert!(matches!(s.execute("layer.smartFilter.setParams", json!({"params": {"amount": 80}})), Err(EngineError::Disabled(..))));
    let r = s.execute("layer.smartFilter.setParams", json!({"layer": so, "index": 0, "params": {"amount": 80}})).unwrap();
    assert_eq!(r, json!({"layer": so}));
    assert_eq!(filter(&s).params["amount"], json!(80));
    s.execute("layer.smartFilter.setVisible", json!({"layer": so, "visible": false})).unwrap();
    assert!(!filter(&s).visible);
    assert_eq!(active(&s), curves, "the active layer stays");
    // A target that isn't a smart object with filters is still refused, and the active layer stays.
    assert!(matches!(s.execute("layer.smartFilter.setParams", json!({"layer": curves, "params": {}})), Err(EngineError::Disabled(..))));
    assert!(s.execute("layer.smartFilter.setParams", json!({"layer": u64::MAX, "params": {}})).is_err());
    assert_eq!(active(&s), curves);
}

/// #4271: dragging smart filters onto another smart object moves them, ⌥-dragging copies them;
/// one filter or all of them (with the filter mask), each in one undo step.
#[test]
fn smart_filters_move_or_copy_to_another_smart_object() {
    let mut s = session(8);
    paint(&mut s);
    let a = convert(&mut s);
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 16, "height": 48})).unwrap();
    s.execute("filter.other.offset", json!({"horizontal": 5, "undefinedAreas": "transparent"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 3})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    paint(&mut s);
    let b = convert(&mut s);
    let pixel = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    let so = |s: &Session, id: u64| match &s.active().unwrap().doc.layer(LayerId(id)).unwrap().content {
        LayerContent::Smart(sm) => sm.clone(),
        other => panic!("not smart: {}", other.kind_name()),
    };
    let commands = |sm: &SmartObject| sm.smart_filters.iter().map(|f| f.command.clone()).collect::<Vec<_>>();
    let (offset, blur) = ("filter.other.offset", "filter.blur.gaussianBlur");
    assert_eq!(commands(&so(&s, a)), [offset, blur]);
    assert!(so(&s, a).filter_mask.is_some());
    let before = flat(&s);

    // ⌥-drag the blur: B gets a copy (re-rendered), A keeps it.
    s.execute("layer.smartFilter.transfer", json!({"from": a, "to": b, "filter": 1, "copy": true})).unwrap();
    assert_eq!(commands(&so(&s, b)), [blur]);
    assert_eq!(commands(&so(&s, a)), [offset, blur]);
    assert!(so(&s, b).filter_mask.is_none(), "one filter comes without the mask");
    assert!(max_diff(&flat(&s), &before) > 1e-3, "B is blurred");
    s.undo();
    assert!(so(&s, b).smart_filters.is_empty());
    assert_eq!(flat(&s), before);

    // Drag the offset: it moves to the top of B's filters.
    s.redo();
    s.execute("layer.smartFilter.transfer", json!({"from": a, "to": b, "filter": 0})).unwrap();
    assert_eq!(commands(&so(&s, a)), [blur]);
    assert_eq!(commands(&so(&s, b)), [blur, offset]);

    // Drag the Smart Filters row: all of A's filters and its filter mask move to B.
    let mask = so(&s, a).filter_mask;
    s.execute("layer.smartFilter.transfer", json!({"from": a, "to": b})).unwrap();
    assert!(so(&s, a).smart_filters.is_empty() && so(&s, a).filter_mask.is_none());
    assert_eq!(commands(&so(&s, b)), [blur, offset, blur]);
    assert_eq!(so(&s, b).filter_mask, mask);
    s.undo();
    assert_eq!(so(&s, a).smart_filters.len(), 1);
    assert_eq!(so(&s, b).smart_filters.len(), 2);

    // Refused: onto itself, onto an empty layer (Convert to Smart Object refuses it, #12991), a bad index, no filters.
    let transfer = |s: &mut Session, p: Value| s.execute("layer.smartFilter.transfer", p);
    assert!(transfer(&mut s, json!({"from": a, "to": a})).is_err());
    assert!(transfer(&mut s, json!({"from": a, "to": pixel})).is_err());
    assert!(transfer(&mut s, json!({"from": a, "to": b, "filter": 5})).is_err());
    assert!(transfer(&mut s, json!({"from": a, "to": b, "index": 0})).is_err(), "`index` isn't taken for `filter`");
    assert!(transfer(&mut s, json!({"from": pixel, "to": b})).is_err());
    s.execute("layer.smartFilter.clearSmartFilters", json!({"layer": a})).unwrap();
    assert!(transfer(&mut s, json!({"from": a, "to": b})).is_err());
    assert_eq!(so(&s, b).smart_filters.len(), 2, "nothing changed");
}

#[test]
fn selection_becomes_the_filter_mask() {
    let mut s = session(8);
    paint(&mut s);
    let original = flat(&s);
    convert(&mut s);
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 16, "height": 48})).unwrap();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 3})).unwrap();
    assert!(active_smart(&s).filter_mask.is_some());
    let px = flat(&s);
    let at = |v: &Vec<[f32; 4]>, x: i32, y: i32| v[(y * W + x) as usize];
    assert_eq!(at(&px, 30, 20), at(&original, 30, 20), "outside the mask: unfiltered");
    assert_ne!(at(&px, 6, 20), at(&original, 6, 20), "inside the mask: filtered");
    s.execute("layer.smartFilter.disableFilterMask", json!({})).unwrap();
    assert_ne!(at(&flat(&s), 30, 20), at(&original, 30, 20));
    s.execute("layer.smartFilter.deleteFilterMask", json!({})).unwrap();
    assert!(active_smart(&s).filter_mask.is_none());
    assert!(!s.is_enabled("layer.smartFilter.deleteFilterMask"));
    // A Photoshop action deletes the mask Photoshop adds by default: with `ifPresent`, no mask
    // is no step and no error. A layer that isn't a smart object still refuses.
    let steps = s.active().unwrap().history.past_len();
    assert_eq!(s.execute("layer.smartFilter.deleteFilterMask", json!({"ifPresent": true})).unwrap(), Value::Null);
    assert_eq!(s.active().unwrap().history.past_len(), steps);
    s.execute("layer.new.layer", json!({})).unwrap();
    assert!(s.execute("layer.smartFilter.deleteFilterMask", json!({"ifPresent": true})).is_err());
}

/// #5619: deleting (or dragging away) the last smart filter removes the filter mask with it, so
/// the next filter takes the new selection instead of the old one.
#[test]
fn removing_the_last_filter_removes_its_filter_mask() {
    let mut s = session(8);
    paint(&mut s);
    let original = flat(&s);
    let a = convert(&mut s);
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 16, "height": 48})).unwrap();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 3})).unwrap();
    assert!(active_smart(&s).filter_mask.is_some());
    s.execute("layer.smartFilter.delete", json!({})).unwrap();
    assert!(active_smart(&s).filter_mask.is_none(), "the last filter takes its mask along");
    s.execute("select.rect", json!({"x": 20, "y": 0, "width": 20, "height": 48})).unwrap();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 3})).unwrap();
    let px = flat(&s);
    let at = |v: &Vec<[f32; 4]>, x: i32, y: i32| v[(y * W + x) as usize];
    assert_eq!(at(&px, 6, 20), at(&original, 6, 20), "the old selection is not filtered");
    assert_ne!(at(&px, 30, 20), at(&original, 30, 20), "the new selection is filtered");

    // Dragging the only filter to another smart object leaves no mask behind either.
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    paint(&mut s);
    let b = convert(&mut s);
    s.execute("layer.smartFilter.transfer", json!({"from": a, "to": b, "filter": 0})).unwrap();
    let doc = &s.active().unwrap().doc;
    let LayerContent::Smart(sm) = &doc.layer(LayerId(a)).unwrap().content else { panic!("not smart") };
    assert!(sm.smart_filters.is_empty() && sm.filter_mask.is_none());
}

/// Scales `id` to 10 % around the origin and back, returning the composite.
fn shrink_and_grow(s: &mut Session, id: u64) -> Vec<[f32; 4]> {
    s.execute("edit.transform", json!({"layer": id, "matrix": [0.1, 0, 0, 0.1, 0, 0]})).unwrap();
    s.execute("edit.transform", json!({"layer": id, "matrix": [10, 0, 0, 10, 0, 0]})).unwrap();
    flat(s)
}

#[test]
fn transforms_re_render_from_source_losslessly() {
    let mut raster = session(8);
    paint(&mut raster);
    let original = flat(&raster);
    let rid = raster.active().unwrap().active_layer.unwrap().0;
    let raster_result = shrink_and_grow(&mut raster, rid);

    let mut smart = session(8);
    paint(&mut smart);
    let sid = convert(&mut smart);
    // Scaled down, the smart object really is small...
    smart.execute("edit.transform", json!({"layer": sid, "matrix": [0.1, 0, 0, 0.1, 0, 0]})).unwrap();
    let small = active_smart(&smart).cache.unwrap().content_bounds();
    assert!(small.width() <= 7, "{small:?}");
    // ...and scaled back up it is the original again.
    smart.execute("edit.transform", json!({"layer": sid, "matrix": [10, 0, 0, 10, 0, 0]})).unwrap();
    let smart_result = flat(&smart);
    let (es, er) = (mean_diff(&smart_result, &original), mean_diff(&raster_result, &original));
    assert!(es < 1e-6, "smart error {es}");
    assert!(er > 0.02, "raster error {er}");
    // A non-integer move re-renders with bicubic; moving back is exact again.
    smart.execute("edit.transform", json!({"layer": sid, "matrix": [1, 0, 0, 1, 0.5, 0.25]})).unwrap();
    assert!(max_diff(&flat(&smart), &original) > 0.01);
    smart.execute("edit.transform", json!({"layer": sid, "matrix": [1, 0, 0, 1, -0.5, -0.25]})).unwrap();
    assert!(max_diff(&flat(&smart), &original) < 1e-6);
    // Whole-pixel moves (Move tool) shift without re-rendering.
    smart.execute("layer.translate", json!({"dx": 3, "dy": -2})).unwrap();
    assert_eq!(active_smart(&smart).transform, Affine::translate(-3.0, 3.0));
    // Perspective keeps the full projective placement (and stays a smart object).
    smart.execute("edit.transform", json!({"layer": sid, "quad": [[0, 0], [10, 0], [12, 10], [-2, 10]]})).unwrap();
    assert!(active_smart(&smart).perspective.is_some());
}

/// The contents' box centre in document pixels under `sm`'s placement: what an affine placement is
/// centred on, and where the box centre of a projective one maps to.
fn placed_centre(s: &Session, sm: &SmartObject) -> (f64, f64) {
    let b = crate::smart_cmds::source_box(&s.active().unwrap().doc, sm).unwrap();
    placement(sm).apply((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0)
}

/// The average of the four corners of `sm`'s placement in document pixels: the point Reset
/// Transform keeps (measured in the reference application 2026-11-06, see the #11675 discussion).
/// It is the box centre under an affine placement, and the quad's centre under a projective one.
fn quad_centre(s: &Session, sm: &SmartObject) -> (f64, f64) {
    let b = crate::smart_cmds::source_box(&s.active().unwrap().doc, sm).unwrap();
    let h = placement(sm);
    let (mut x, mut y) = (0.0, 0.0);
    for (u, v) in [(b[0], b[1]), (b[2], b[1]), (b[2], b[3]), (b[0], b[3])] {
        let (px, py) = h.apply(u, v);
        x += px;
        y += py;
    }
    (x / 4.0, y / 4.0)
}

/// Layer ▸ Smart Objects ▸ Reset Transform (#11662): 100 % of the contents' own size, no rotation,
/// skew, Distort or Perspective, and the object stays centred where it is.
#[test]
fn reset_transform_restores_100_percent_in_place() {
    let mut s = session(8);
    paint(&mut s);
    let id = convert(&mut s);
    let fresh = active_smart(&s).cache.unwrap().content_bounds();
    s.execute("edit.transform", json!({"layer": id, "scaleX": 200, "scaleY": 200, "rotate": 30})).unwrap();
    s.execute("layer.translate", json!({"dx": 7, "dy": 4})).unwrap();
    let sm = active_smart(&s);
    assert!(sm.transform.m[0].hypot(sm.transform.m[1]) > 1.5, "the object really is scaled up");
    assert_ne!(sm.transform.m[1], 0.0, "…and rotated");
    let centre = placed_centre(&s, &sm);
    s.execute("layer.smartObjects.resetTransform", json!({})).unwrap();
    let after = active_smart(&s);
    assert!(after.perspective.is_none(), "no projective placement left");
    assert_eq!(&after.transform.m[..4], &[1.0, 0.0, 0.0, 1.0], "100 %, square, neither rotated nor skewed");
    let now = placed_centre(&s, &after);
    assert!((now.0 - centre.0).abs() < 1e-6 && (now.1 - centre.1).abs() < 1e-6, "centred where it was: {now:?} vs {centre:?}");
    let r = after.cache.unwrap().content_bounds();
    assert_eq!((r.width(), r.height()), (fresh.width(), fresh.height()), "the contents at their own size");
    // Re-rendered from the source rather than resampled from the rotated pixels: the reset object
    // is exactly the converted layer moved by the same whole-pixel distance.
    let mut control = session(8);
    paint(&mut control);
    convert(&mut control);
    control.execute("layer.translate", json!({"dx": 7, "dy": 4})).unwrap();
    let (got, want) = (flat(&s), flat(&control));
    assert!(max_diff(&got, &want) < 1e-6, "lossless reset (mean {})", mean_diff(&got, &want));
    // Already reset: the second run changes nothing.
    s.execute("layer.smartObjects.resetTransform", json!({})).unwrap();
    assert_eq!(active_smart(&s).transform, after.transform, "idempotent");
}

/// Reset Transform takes the Warp back with the transform and keeps the smart filter stack:
/// measured in the reference application 2026-11-06 (an Arc 50 warp came back as no warp at all),
/// see the #11675 discussion.
#[test]
fn reset_transform_clears_the_warp_and_keeps_the_smart_filters() {
    let mut s = session(8);
    paint(&mut s);
    let id = convert(&mut s);
    s.execute("edit.transform.warp", json!({"style": "arc", "bend": 30})).unwrap();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    let before = active_smart(&s);
    assert!(before.warp.is_some(), "the fixture is warped");
    let r = before.cache.unwrap().content_bounds();
    let (x0, y0, x1, y1) = (f64::from(r.x0), f64::from(r.y0), f64::from(r.x1), f64::from(r.y1));
    s.execute("edit.transform", json!({"layer": id, "rect": [x0, y0, x1, y1], "quad": [[x0, y0], [x1, y0], [x1 - 12.0, y1 - 8.0], [x0, y1]]})).unwrap();
    assert!(active_smart(&s).perspective.is_some(), "Distort keeps a projective placement");
    let centre = quad_centre(&s, &active_smart(&s));
    s.execute("layer.smartObjects.resetTransform", json!({})).unwrap();
    let after = active_smart(&s);
    assert!(after.warp.is_none(), "the Warp goes with the transform, as the reference does");
    assert_eq!(after.smart_filters.len(), 1, "the smart filter stack stays");
    assert!(after.perspective.is_none(), "Distort is cleared");
    assert_eq!(&after.transform.m[..4], &[1.0, 0.0, 0.0, 1.0]);
    let now = placed_centre(&s, &after);
    assert!((now.0 - centre.0).abs() < 1e-6 && (now.1 - centre.1).abs() < 1e-6, "centred where it was: {now:?} vs {centre:?}");
    s.execute("layer.smartObjects.resetTransform", json!({})).unwrap();
    let again = active_smart(&s);
    assert_eq!(again.transform, after.transform, "idempotent");
    assert!(again.warp.is_none(), "and still unwarpd");
}

/// The centre Reset Transform keeps is the average of the placement's four corners, not the point
/// its box centre maps to: they differ once Distort or Perspective bends the quad, and the
/// reference application keeps the corners' average (measured 2026-11-06, #11675 discussion).
#[test]
fn reset_transform_centres_a_distorted_object_on_its_corner_average() {
    let mut s = session(8);
    paint(&mut s);
    let id = convert(&mut s);
    let r = active_smart(&s).cache.unwrap().content_bounds();
    let (x0, y0, x1, y1) = (f64::from(r.x0), f64::from(r.y0), f64::from(r.x1), f64::from(r.y1));
    let quad = [[x0 - 10.0, y0 - 6.0], [x1 + 26.0, y0 - 2.0], [x1 + 4.0, y1 + 18.0], [x0 - 16.0, y1 + 8.0]];
    s.execute("edit.transform", json!({"layer": id, "rect": [x0, y0, x1, y1], "quad": quad})).unwrap();
    let sm = active_smart(&s);
    assert!(sm.perspective.is_some(), "a projective placement");
    let corners = quad_centre(&s, &sm);
    let middle = placed_centre(&s, &sm);
    assert!((corners.0 - middle.0).abs() + (corners.1 - middle.1).abs() > 1.0, "the fixture splits the two centres: {corners:?} vs {middle:?}");
    s.execute("layer.smartObjects.resetTransform", json!({})).unwrap();
    let after = active_smart(&s);
    assert_eq!(&after.transform.m[..4], &[1.0, 0.0, 0.0, 1.0], "100 %, square");
    assert!(after.perspective.is_none() && after.warp.is_none(), "no projective placement or warp left");
    let now = placed_centre(&s, &after);
    assert!((now.0 - corners.0).abs() < 1e-6 && (now.1 - corners.1).abs() < 1e-6, "centred on the corners: {now:?} vs {corners:?}");
    assert!((now.0 - middle.0).abs() + (now.1 - middle.1).abs() > 1.0, "not on the point the box centre mapped to");
}

/// A stack holding a filter this build can't apply can't be re-rendered without the warp, so Reset
/// Transform refuses the whole step instead of recording the old warped pixels at the new
/// placement: no history state, and placement, warp and stack left exactly as they were.
#[test]
fn reset_transform_refuses_a_stack_it_cannot_re_render() {
    let mut s = session(8);
    paint(&mut s);
    convert(&mut s);
    s.execute("edit.transform.warp", json!({"style": "arc", "bend": 30})).unwrap();
    s.execute("edit.transform", json!({"scaleX": 160, "scaleY": 160})).unwrap();
    // A smart filter whose command this build doesn't have, as an imported PSD leaves it.
    s.edit("unsupported filter", |doc, active| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(active.unwrap()).unwrap().content else { panic!("a smart object") };
        sm.smart_filters.push(SmartFilter {
            command: UNSUPPORTED_FILTER.into(),
            params: json!({"name": "Camera Raw Filter"}),
            blend: BlendMode::Normal,
            opacity: 1.0,
            visible: true,
        });
        Ok(())
    })
    .unwrap();
    let before = active_smart(&s);
    assert!(!super::rendering::unapplied_filters(&before).is_empty(), "the fixture's filter can't be applied");
    let states = s.active().unwrap().history.entries().len();
    let err = s.execute("layer.smartObjects.resetTransform", json!({})).unwrap_err().to_string();
    assert!(err.contains("Camera Raw Filter"), "the error names the filter that blocks it: {err}");
    let after = active_smart(&s);
    assert_eq!(after.transform, before.transform, "the placement is left alone");
    assert_eq!(after.warp, before.warp, "the warp is still there");
    assert_eq!(after.smart_filters, before.smart_filters, "so is the stack");
    assert_eq!(s.active().unwrap().history.entries().len(), states, "a refused step records no history state");
    // Only this step is refused: with the stack gone the same object resets normally.
    s.execute("layer.smartFilter.clearSmartFilters", json!({})).unwrap();
    s.execute("layer.smartObjects.resetTransform", json!({})).unwrap();
    let cleared = active_smart(&s);
    assert_eq!(&cleared.transform.m[..4], &[1.0, 0.0, 0.0, 1.0], "then the reset goes through");
    assert!(cleared.warp.is_none(), "with the warp");
}

/// A filter this build can't apply (a PSD's Camera Raw Filter) shows only in the pixels the file
/// came with. Hiding it, toggling the stack or moving it would re-render without it and lose that
/// effect for good, also once shown again, so those edits are refused (#15448). Deleting it still
/// re-renders from the contents.
#[test]
fn smart_filter_edits_keep_the_effect_of_a_filter_they_cannot_re_render() {
    let mut s = session(8);
    paint(&mut s);
    let unfiltered = flat(&s);
    convert(&mut s);
    s.execute("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    // As an imported PSD leaves it: the kept filter on top, its effect only in the cached pixels.
    s.edit("imported", |doc, active| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(active.unwrap()).unwrap().content else { panic!("a smart object") };
        sm.smart_filters.push(SmartFilter {
            command: UNSUPPORTED_FILTER.into(),
            params: json!({"name": "Camera Raw Filter"}),
            blend: BlendMode::Normal,
            opacity: 1.0,
            visible: true,
        });
        sm.cache.as_mut().unwrap().fill_rect(Rect::new(0, 0, W, H), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    let baked = flat(&s);
    let stack = active_smart(&s).smart_filters;
    let states = s.active().unwrap().history.entries().len();
    for (cmd, p) in [
        ("layer.smartFilter.setVisible", json!({"index": 1})),
        ("layer.smartFilter.disableSmartFilters", json!({})),
        ("layer.smartFilter.move", json!({"index": 1, "to": 0})),
        ("layer.smartFilter.setVisible", json!({"index": 0})),
        ("layer.smartFilter.delete", json!({"index": 0})),
    ] {
        let err = s.execute(cmd, p).unwrap_err().to_string();
        assert!(err.contains("Camera Raw Filter"), "{cmd}: the error names the filter: {err}");
        assert_eq!(flat(&s), baked, "{cmd}: the imported effect stays");
        assert_eq!(active_smart(&s).smart_filters, stack, "{cmd}: the stack is left alone");
        assert_eq!(s.active().unwrap().history.entries().len(), states, "{cmd}: no history state");
    }
    s.execute("layer.smartFilter.delete", json!({"index": 1})).unwrap();
    assert_eq!(active_smart(&s).smart_filters.len(), 1, "deleting the kept filter goes through");
    assert!(max_diff(&flat(&s), &baked) > 0.1, "and re-renders from the contents");
    s.execute("layer.smartFilter.setVisible", json!({"index": 0})).unwrap();
    assert_eq!(flat(&s), unfiltered, "then the stack edits as usual");
}

/// A kept filter with no baked effect cannot be activated by a re-render that cannot apply it.
#[test]
fn smart_filter_activation_refuses_missing_effects_and_leaves_the_stack_editable() {
    for (visible, enabled, command, params) in [
        (false, true, "layer.smartFilter.setVisible", json!({"index": 0, "visible": true})),
        (true, false, "layer.smartFilter.disableSmartFilters", json!({"enabled": true})),
    ] {
        let mut s = session(8);
        paint(&mut s);
        convert(&mut s);
        s.edit("imported hidden effect", |doc, active| {
            let sm = super::filters::smart_mut(doc, active.unwrap())?;
            sm.filters_enabled = enabled;
            sm.smart_filters.push(SmartFilter {
                command: UNSUPPORTED_FILTER.into(),
                params: json!({"name": "Camera Raw Filter"}),
                blend: BlendMode::Normal,
                opacity: 1.0,
                visible,
            });
            Ok(())
        })
        .unwrap();
        let unfiltered = flat(&s);
        let before = s.active().unwrap().doc.clone();
        let steps = s.active().unwrap().history.entries().len();
        let error = s.execute(command, params).unwrap_err().to_string();
        assert!(error.contains("Camera Raw Filter") && error.contains("cannot render"), "{command}: {error}");
        assert_eq!(s.active().unwrap().doc, before, "{command} must leave the pixels and stack alone");
        assert_eq!(s.active().unwrap().history.entries().len(), steps);
        // A hidden or disabled kept filter does not prevent adding a supported one and removing
        // the unsupported entry. The supported blur can then be made visible normally.
        s.execute("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
        s.execute("layer.smartFilter.delete", json!({"index": 0})).unwrap();
        if !enabled {
            s.execute("layer.smartFilter.disableSmartFilters", json!({"enabled": true})).unwrap();
        }
        assert!(max_diff(&flat(&s), &unfiltered) > 0.01, "the remaining supported stack can still be rendered");
    }
}

/// Copying from imported pixels must not claim to put an unsupported visible effect on another
/// object's pixels. Copying a supported filter or a hidden record remains possible.
#[test]
fn smart_filter_copy_refuses_unrenderable_visible_filters_on_enabled_destinations() {
    let mut s = session(8);
    paint(&mut s);
    let from = convert(&mut s);
    s.execute("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    s.edit("imported effects", |doc, active| {
        let sm = super::filters::smart_mut(doc, active.unwrap())?;
        let kept = SmartFilter {
            command: UNSUPPORTED_FILTER.into(),
            params: json!({"name": "Camera Raw Filter"}),
            blend: BlendMode::Normal,
            opacity: 1.0,
            visible: true,
        };
        sm.smart_filters.extend([kept.clone(), SmartFilter { visible: false, ..kept }]);
        sm.cache.as_mut().unwrap().fill_rect(Rect::new(0, 0, W, H), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    let source = active_smart(&s);
    s.execute("layer.new.layer", json!({})).unwrap();
    paint(&mut s);
    let to = convert(&mut s);
    let before = s.active().unwrap().doc.clone();
    let steps = s.active().unwrap().history.entries().len();
    for params in [json!({"from": from, "to": to, "filter": 1, "copy": true}), json!({"from": from, "to": to, "copy": true})] {
        let error = s.execute("layer.smartFilter.transfer", params).unwrap_err().to_string();
        assert!(error.contains("Camera Raw Filter") && error.contains("cannot render"), "{error}");
        assert_eq!(s.active().unwrap().doc, before, "a refused copy cannot touch either object's pixels or stack");
        assert_eq!(s.active().unwrap().history.entries().len(), steps);
    }
    for index in [0, 2] {
        s.execute("layer.smartFilter.transfer", json!({"from": from, "to": to, "filter": index, "copy": true})).unwrap();
    }
    assert_eq!(active_smart(&s).smart_filters, [source.smart_filters[0].clone(), source.smart_filters[2].clone()]);
    assert_eq!(super::filters::smart(&s.active().unwrap().doc, LayerId(from)).unwrap(), &source);
    // While disabled, storing the record is harmless; it must not later be enabled as though
    // its pixels had been rendered.
    s.execute("layer.smartFilter.disableSmartFilters", json!({"enabled": false})).unwrap();
    s.execute("layer.smartFilter.transfer", json!({"from": from, "to": to, "filter": 1, "copy": true})).unwrap();
    let disabled = active_smart(&s);
    let error = s.execute("layer.smartFilter.disableSmartFilters", json!({"enabled": true})).unwrap_err().to_string();
    assert!(error.contains("Camera Raw Filter") && error.contains("cannot render"), "{error}");
    assert_eq!(active_smart(&s), disabled);
    s.execute("layer.smartFilter.delete", json!({"index": 2})).unwrap();
    s.execute("layer.smartFilter.disableSmartFilters", json!({"enabled": true})).unwrap();
    assert!(active_smart(&s).filters_enabled);
}

#[test]
fn a_smart_filter_edit_excludes_only_the_removed_kept_entry() {
    let mut s = session(8);
    paint(&mut s);
    convert(&mut s);
    s.edit("imported", |doc, active| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(active.unwrap()).unwrap().content else { panic!("a smart object") };
        let visible = SmartFilter {
            command: "filter.unregistered".into(),
            params: json!({"name": "Imported Filter"}),
            blend: BlendMode::Normal,
            opacity: 1.0,
            visible: true,
        };
        sm.smart_filters = vec![SmartFilter { visible: false, ..visible.clone() }, visible];
        Ok(())
    })
    .unwrap();

    assert!(s.execute("layer.smartFilter.setParams", json!({"index": 1, "params": {"radius": 3}})).is_err());
    assert!(s.execute("layer.smartFilter.setVisible", json!({"index": 1, "visible": false})).is_err());
    assert!(s.execute("layer.smartFilter.delete", json!({"index": 0})).is_err());
    assert!(s.execute("filter.blur.gaussianBlur", json!({"radius": 2})).is_err());
    s.execute("layer.smartFilter.delete", json!({"index": 1})).unwrap();
    assert_eq!(active_smart(&s).smart_filters.len(), 1);
    assert!(!active_smart(&s).smart_filters[0].visible);
}

/// With two visible kept filters, deleting either would re-render without the other, so it is
/// refused; the message must not send the user to delete the other one first (a circle).
#[test]
fn deleting_one_of_two_visible_kept_filters_points_to_clearing_them() {
    let mut s = session(8);
    paint(&mut s);
    convert(&mut s);
    s.edit("imported", |doc, active| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(active.unwrap()).unwrap().content else { panic!("a smart object") };
        let kept = SmartFilter {
            command: UNSUPPORTED_FILTER.into(),
            params: json!({"name": "Camera Raw Filter"}),
            blend: BlendMode::Normal,
            opacity: 1.0,
            visible: true,
        };
        sm.smart_filters = vec![kept.clone(), kept];
        Ok(())
    })
    .unwrap();
    let stack = active_smart(&s).smart_filters;
    for index in [0, 1] {
        let err = s.execute("layer.smartFilter.delete", json!({"index": index})).unwrap_err().to_string();
        assert!(err.contains("Camera Raw Filter") && err.contains("clear the smart filters"), "{err}");
        assert!(!err.contains("delete it first"), "{err}");
        assert_eq!(active_smart(&s).smart_filters, stack);
    }
    s.execute("layer.smartFilter.clearSmartFilters", json!({})).unwrap();
    assert!(active_smart(&s).smart_filters.is_empty());
}

/// Enabled for a smart object only, and one undo step back (#11662).
#[test]
fn reset_transform_needs_a_smart_object_and_undoes_in_one_step() {
    let mut empty = crate::session();
    assert!(!empty.is_enabled("layer.smartObjects.resetTransform"), "no document");
    assert!(empty.execute("layer.smartObjects.resetTransform", json!({})).is_err());
    let mut s = session(8);
    paint(&mut s);
    let plain = s.active().unwrap().active_layer.unwrap().0;
    assert!(!s.is_enabled("layer.smartObjects.resetTransform"), "a pixel layer has no placement to reset");
    assert!(s.execute("layer.smartObjects.resetTransform", json!({"layer": plain})).is_err());
    let id = convert(&mut s);
    assert!(s.is_enabled("layer.smartObjects.resetTransform"));
    s.execute("edit.transform", json!({"layer": id, "matrix": [2, 0, 0, 2, 0, 0]})).unwrap();
    let scaled = active_smart(&s);
    s.execute("layer.smartObjects.resetTransform", json!({})).unwrap();
    assert_eq!(&active_smart(&s).transform.m[..4], &[1.0, 0.0, 0.0, 1.0]);
    s.execute("edit.undo", json!({})).unwrap();
    let back = active_smart(&s);
    assert_eq!(back.transform, scaled.transform, "one history step back to the scaled placement");
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(&active_smart(&s).transform.m[..4], &[1.0, 0.0, 0.0, 1.0], "…and forward again");
    // Hostile targets are refused, never acted on.
    assert!(s.execute("layer.smartObjects.resetTransform", json!({"layer": u64::MAX})).is_err());
    assert!(s.execute("layer.smartObjects.resetTransform", json!({"layer": "nope"})).is_err());
    // A locked layer can't be moved.
    assert_eq!(s.active().unwrap().selected_layers(), &[LayerId(id)]);
    s.execute("layer.lockLayers", json!({"position": true})).unwrap();
    let locked = active_smart(&s).transform;
    assert!(s.execute("layer.smartObjects.resetTransform", json!({})).is_err());
    assert_eq!(active_smart(&s).transform, locked, "the placement is left alone");
}

#[test]
fn filters_follow_transforms() {
    let mut s = session(16);
    paint(&mut s);
    let id = convert(&mut s);
    s.execute("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    let blurred = flat(&s);
    s.execute("edit.transform", json!({"layer": id, "matrix": [2, 0, 0, 2, 0, 0]})).unwrap();
    assert_eq!(active_smart(&s).smart_filters.len(), 1);
    s.execute("edit.transform", json!({"layer": id, "matrix": [0.5, 0, 0, 0.5, 0, 0]})).unwrap();
    assert!(max_diff(&flat(&s), &blurred) < 1e-6, "filter re-applied to the re-rendered source");
}

#[test]
fn resized_contents_preserve_inset_warp() {
    use photocraft_geom::warp::{BezierMesh, Warp, WarpStyle};

    let bounds = [2.0, 1.0, 9.0, 6.0];
    for warp in [Warp::preset(WarpStyle::Arc, 20.0, bounds), Warp::custom(BezierMesh::identity(bounds, 1, 1), bounds)] {
        let mut s = session(8);
        s.edit("paint", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 12, 8), &[0.0, 0.4, 0.8, 1.0]);
            Ok(())
        })
        .unwrap();
        let id = LayerId(convert(&mut s));
        s.edit("inset warp", |doc, _| {
            smart_mut(doc, id)?.warp = Some(warp.clone());
            Ok(())
        })
        .unwrap();
        let placed = |s: &Session| crate::warp_cmds::smart_warp_doc_space(s.documents()[0].doc.layer(id).unwrap()).unwrap();
        let before = placed(&s);
        s.execute("layer.smartObjects.editContents", json!({"layer": id.0})).unwrap();
        s.execute("image.imageSize", json!({"percent": 200})).unwrap();
        s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
        assert_eq!(placed(&s).bounds, before.bounds);
    }
}

#[test]
fn resized_contents_keep_each_parent_frame() {
    let mut s = session(8);
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(7, 5, 19, 13), &[0.0, 0.4, 0.8, 1.0]);
        Ok(())
    })
    .unwrap();
    let original = convert(&mut s);
    let copy = s.execute("layer.duplicate", json!({})).unwrap()["layer"].as_u64().unwrap();
    s.execute("edit.transform", json!({"layer": copy, "matrix": [0, 1, -1, 0, 48, 8]})).unwrap();
    let frames = |s: &Session| {
        let doc = &s.documents()[0].doc;
        [original, copy].map(|id| smart(doc, LayerId(id)).unwrap().cache.as_ref().unwrap().content_bounds())
    };
    let before = frames(&s);
    s.execute("layer.smartObjects.editContents", json!({"layer": original})).unwrap();
    s.execute("image.imageSize", json!({"percent": 200})).unwrap();
    let resized = s.active().unwrap().doc.size;
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    assert_eq!(frames(&s), before);
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    s.execute("file.close", json!({})).unwrap();
    assert_eq!(frames(&s), before, "saving again must not compound the fit");
    s.execute("layer.smartObjects.editContents", json!({"layer": copy})).unwrap();
    assert_eq!(s.active().unwrap().doc.size, resized);
}

fn sized_session(width: u32, height: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": width, "height": height, "depth": 8})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s
}

#[test]
fn canvas_size_in_edit_contents_keeps_pixel_scale_and_centres() {
    let mut s = sized_session(200, 160);
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(70, 50, 98, 85), &[0.0, 0.4, 0.8, 1.0]);
        Ok(())
    })
    .unwrap();
    let original = convert(&mut s);
    let copy = s.execute("layer.duplicate", json!({})).unwrap()["layer"].as_u64().unwrap();
    s.execute("edit.transform", json!({"layer": copy, "matrix": [0, 1, -1, 0, 180, 10]})).unwrap();
    let frames = |s: &Session| {
        let doc = &s.documents()[0].doc;
        [original, copy].map(|id| smart(doc, LayerId(id)).unwrap().cache.as_ref().unwrap().content_bounds())
    };
    let before = frames(&s);

    s.execute("layer.smartObjects.editContents", json!({"layer": original})).unwrap();
    s.execute("image.canvasSize", json!({"width": 128, "height": 95})).unwrap();
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    assert_eq!(frames(&s), before, "Canvas Size must keep pixel scale and centre the art");
    let tr = smart(&s.documents()[0].doc, LayerId(original)).unwrap().transform;
    assert_eq!(tr, Affine::translate(20.0, 20.0), "128x95 canvas should be centred on the old 28x35 frame at (70, 50)");

    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    assert_eq!(frames(&s), before, "saving again must not compound the placement");
    assert_eq!(smart(&s.documents()[0].doc, LayerId(original)).unwrap().transform, tr);
}

#[test]
fn crop_and_trim_in_edit_contents_keep_pixel_scale_and_centre() {
    // Plain Crop (non-resampling) keeps pixel scale and centres the cropped canvas on the old frame.
    let mut s = sized_session(120, 100);
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(40, 35, 80, 65), &[0.8, 0.2, 0.1, 1.0]);
        Ok(())
    })
    .unwrap();
    let id = convert(&mut s);
    s.execute("layer.smartObjects.editContents", json!({"layer": id})).unwrap();
    s.execute("image.crop", json!({"x": 10, "y": 5, "width": 20, "height": 16})).unwrap();
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    let sm = smart(&s.documents()[0].doc, LayerId(id)).unwrap();
    assert_eq!(sm.cache.as_ref().unwrap().content_bounds(), Rect::new(50, 42, 70, 58));
    assert_eq!(sm.transform, Affine::translate(50.0, 42.0));

    // Trim keeps pixel scale and centres the trimmed canvas on the old frame.
    let mut s = sized_session(120, 100);
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(40, 35, 80, 65), &[0.2, 0.7, 0.3, 1.0]);
        Ok(())
    })
    .unwrap();
    let id = convert(&mut s);
    s.execute("layer.smartObjects.editContents", json!({"layer": id})).unwrap();
    s.edit("shrink painted core", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surf.fill_rect(Rect::new(0, 0, 40, 30), &[0.0, 0.0, 0.0, 0.0]);
        surf.fill_rect(Rect::new(10, 9, 30, 21), &[0.2, 0.7, 0.3, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("image.trim", json!({"basedOn": "transparent"})).unwrap();
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    let sm = smart(&s.documents()[0].doc, LayerId(id)).unwrap();
    assert_eq!(sm.cache.as_ref().unwrap().content_bounds(), Rect::new(50, 44, 70, 56));
    assert_eq!(sm.transform, Affine::translate(50.0, 44.0));
}

#[test]
fn resample_and_canvas_change_with_undo_in_edit_contents() {
    let mut s = sized_session(160, 120);
    // Use plain Bicubic so downsampling a padded canvas doesn't add Bicubic Automatic's 1px halo (#28338/#28339).
    s.edit_prefs(|p| p.general.image_interpolation = crate::prefs::Interpolation::Bicubic);
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(70, 52, 90, 68), &[0.1, 0.5, 0.9, 1.0]);
        Ok(())
    })
    .unwrap();
    let id = convert(&mut s);
    let bounds = |s: &Session| smart(&s.documents()[0].doc, LayerId(id)).unwrap().cache.as_ref().unwrap().content_bounds();
    let before = bounds(&s);

    s.execute("layer.smartObjects.editContents", json!({"layer": id})).unwrap();
    // An undone resample must not leak into a later Canvas Size save.
    s.execute("image.imageSize", json!({"percent": 200})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    s.execute("image.canvasSize", json!({"width": 60, "height": 36})).unwrap();
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    assert_eq!(bounds(&s), before, "undone resample must not scale a later Canvas Size");
    assert_eq!(smart(&s.documents()[0].doc, LayerId(id)).unwrap().transform, Affine::translate(50.0, 42.0));

    // A real resample after Canvas Size fits the widened frame, and undoing it restores the frame.
    s.execute("image.imageSize", json!({"percent": 200})).unwrap();
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    assert_eq!(bounds(&s), before, "Image Size after Canvas Size must preserve the art bounds");
    let tr_200 = smart(&s.documents()[0].doc, LayerId(id)).unwrap().transform;
    assert_eq!(tr_200, Affine { m: [0.5, 0.0, 0.0, 0.5, 50.0, 42.0] });

    // Undoing the parent update and saving the resampled child again must still fit the parent frame.
    let child = s.active_index().unwrap();
    s.set_active(0);
    assert!(s.undo());
    s.set_active(child);
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    assert_eq!(bounds(&s), before, "resaving after parent Undo must still fit the frame");
    assert_eq!(smart(&s.documents()[0].doc, LayerId(id)).unwrap().transform, tr_200);

    // Undoing the resample in the child and saving again restores 1:1 scale on the 60x36 canvas.
    s.execute("edit.undo", json!({})).unwrap();
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    assert_eq!(bounds(&s), before, "undoing resample in child and resaving must restore pixel scale");
    assert_eq!(smart(&s.documents()[0].doc, LayerId(id)).unwrap().transform, Affine::translate(50.0, 42.0));
}

#[test]
fn color_sampler_undo_redo_after_resample_keeps_scale_in_edit_contents() {
    let mut s = sized_session(160, 120);
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(70, 52, 90, 68), &[0.1, 0.5, 0.9, 1.0]);
        Ok(())
    })
    .unwrap();
    let id = convert(&mut s);
    let before = smart(&s.documents()[0].doc, LayerId(id)).unwrap().cache.as_ref().unwrap().content_bounds();

    s.execute("layer.smartObjects.editContents", json!({"layer": id})).unwrap();
    s.execute("image.imageSize", json!({"percent": 200})).unwrap();
    s.edit_color_samplers("Color Sampler", vec![[4.0, 4.0]], None).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    s.execute("edit.redo", json!({})).unwrap();
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();

    let sm = smart(&s.documents()[0].doc, LayerId(id)).unwrap();
    assert_eq!(sm.cache.as_ref().unwrap().content_bounds(), before, "redoing a Color Sampler step after Image Size must keep the resampled scale");
    assert_eq!(sm.transform, Affine { m: [0.5, 0.0, 0.0, 0.5, 70.0, 52.0] });
}

#[test]
fn non_doc_history_steps_after_resample_keep_scale() {
    // 1. Copy Style
    let mut s = sized_session(40, 40);
    s.execute("image.imageSize", json!({"percent": 200})).unwrap();
    s.execute("layer.layerStyle.copyLayerStyle", json!({})).unwrap();
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Copy Style"));
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().resample_scale, [2.0, 0.0, 0.0, 2.0], "undoing Copy Style must keep resampled scale");
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().resample_scale, [2.0, 0.0, 0.0, 2.0], "redoing Copy Style must keep resampled scale");

    // 2. Select Linked Layers
    let mut s = sized_session(40, 40);
    let a = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let b = s.active().unwrap().active_layer.unwrap();
    s.edit("link", |doc, _| {
        doc.layer_mut(a).unwrap().link_group = Some(1);
        doc.layer_mut(b).unwrap().link_group = Some(1);
        Ok(())
    })
    .unwrap();
    s.execute("image.imageSize", json!({"percent": 200})).unwrap();
    s.execute("layer.selectLinkedLayers", json!({})).unwrap();
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Select Linked Layers"));
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().resample_scale, [2.0, 0.0, 0.0, 2.0], "undoing Select Linked Layers must keep resampled scale");
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().resample_scale, [2.0, 0.0, 0.0, 2.0], "redoing Select Linked Layers must keep resampled scale");

    // 3. DocState::add_stand_in_state (non-linear history)
    let mut s = sized_session(40, 40);
    s.active_mut().unwrap().history.non_linear = true;
    s.execute("image.imageSize", json!({"percent": 200})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    assert!(s.active_mut().unwrap().add_stand_in_state());
    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().resample_scale, [2.0, 0.0, 0.0, 2.0], "stand-in state after resample must keep resampled scale");
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().resample_scale, [2.0, 0.0, 0.0, 2.0], "current state after stand-in must keep resampled scale");
}

#[test]
fn revert_after_save_as_in_edit_contents_restores_saved_resample_scale() {
    let mut s = sized_session(100, 100);
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(40, 40, 60, 60), &[0.2, 0.6, 0.8, 1.0]);
        Ok(())
    })
    .unwrap();
    let id = convert(&mut s);
    let before = smart(&s.documents()[0].doc, LayerId(id)).unwrap().cache.as_ref().unwrap().content_bounds();

    s.execute("layer.smartObjects.editContents", json!({"layer": id})).unwrap();
    let saved_bytes = photocraft_io::export(&s.active().unwrap().doc, "pcraft", &photocraft_io::ExportOptions::default()).unwrap().bytes;
    s.saved_to("child.pcraft".into());
    assert_eq!(s.active().unwrap().saved_resample_scale, crate::doc_state::IDENTITY_SCALE_MATRIX);

    s.execute("image.imageSize", json!({"percent": 200})).unwrap();
    assert_eq!(s.active().unwrap().resample_scale, [2.0, 0.0, 0.0, 2.0]);

    crate::file_cmds::revert_with(&mut s, &saved_bytes).unwrap();
    assert_eq!(s.active().unwrap().doc.size, Size::new(20, 20));
    assert_eq!(s.active().unwrap().resample_scale, crate::doc_state::IDENTITY_SCALE_MATRIX, "Revert must restore saved resample_scale");

    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    let sm = smart(&s.documents()[0].doc, LayerId(id)).unwrap();
    assert_eq!(sm.cache.as_ref().unwrap().content_bounds(), before, "saveContents after Revert must keep parent frame at 20x20");
    assert_eq!(sm.transform, Affine::translate(40.0, 40.0));

    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(s.active().unwrap().resample_scale, [2.0, 0.0, 0.0, 2.0], "undoing Revert must restore the pre-Revert 2x scale");
}

#[test]
fn action_brush_source_snapshot_keeps_intermediate_scale_on_edit_contents_save() {
    for clear_at_end in [false, true] {
        let mut s = sized_session(100, 100);
        s.edit("paint", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(40, 40, 60, 60), &[0.2, 0.5, 0.8, 1.0]);
            Ok(())
        })
        .unwrap();
        let id = convert(&mut s);
        let before = smart(&s.documents()[0].doc, LayerId(id)).unwrap().cache.as_ref().unwrap().content_bounds();

        s.execute("layer.smartObjects.editContents", json!({"layer": id})).unwrap();
        s.execute("actions.setHistory", json!({"singleState": true})).unwrap();
        crate::action_history::begin_document_history(&mut s, "ResizeAction");
        s.execute("layer.new.layer", json!({})).unwrap();
        let source_row = s.active().unwrap().history.past_len();
        s.execute("history.setSource", json!({"state": source_row})).unwrap();
        s.execute("image.imageSize", json!({"percent": 200})).unwrap();
        if clear_at_end {
            s.execute("history.clear", json!({})).unwrap();
        }
        crate::action_history::finish_document_history(&mut s);

        let snap_id = s.active().unwrap().snapshots().last().unwrap().id;
        assert!(snap_id > 0, "action consolidation must preserve the intermediate source as a snapshot");
        s.execute("history.selectSnapshot", json!({"snapshot": snap_id})).unwrap();
        s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
        let after = smart(&s.documents()[0].doc, LayerId(id)).unwrap().cache.as_ref().unwrap().content_bounds();
        assert_eq!(after, before, "clear_at_end={clear_at_end}: pre-resize source snapshot must not carry the final 2x scale");
    }
}

#[test]
fn deleting_current_history_state_restores_resample_scale_for_edit_contents() {
    let mut s = sized_session(100, 100);
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(40, 40, 60, 60), &[0.3, 0.6, 0.2, 1.0]);
        Ok(())
    })
    .unwrap();
    let id = convert(&mut s);
    let before = smart(&s.documents()[0].doc, LayerId(id)).unwrap().cache.as_ref().unwrap().content_bounds();

    s.execute("layer.smartObjects.editContents", json!({"layer": id})).unwrap();
    s.execute("history.options", json!({"allowNonLinearHistory": true})).unwrap();
    s.execute("image.imageSize", json!({"percent": 200})).unwrap();
    let current = s.active().unwrap().history.past_len();
    s.execute("history.deleteState", json!({"state": current})).unwrap();
    s.execute("image.canvasSize", json!({"width": 40, "height": 40})).unwrap();
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    let sm = smart(&s.documents()[0].doc, LayerId(id)).unwrap();
    assert_eq!(sm.cache.as_ref().unwrap().content_bounds(), before, "deleted resample state must not leak into Canvas Size save");
    assert_eq!(sm.transform, Affine::translate(30.0, 30.0));
}

#[test]
fn reopened_edit_contents_preserves_scale_after_parent_undo() {
    let mut s = sized_session(100, 100);
    // Use plain Bicubic so downsampling a padded canvas doesn't add Bicubic Automatic's 1px halo (#28338/#28339).
    s.edit_prefs(|p| p.general.image_interpolation = crate::prefs::Interpolation::Bicubic);
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(40, 40, 60, 60), &[0.8, 0.4, 0.1, 1.0]);
        Ok(())
    })
    .unwrap();
    let id = convert(&mut s);
    let bounds = |s: &Session| smart(&s.documents()[0].doc, LayerId(id)).unwrap().cache.as_ref().unwrap().content_bounds();
    let before = bounds(&s);

    // Resample 20x20 -> 40x40, save, then close and reopen Edit Contents.
    s.execute("layer.smartObjects.editContents", json!({"layer": id})).unwrap();
    s.execute("image.imageSize", json!({"percent": 200})).unwrap();
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    let tr_200 = smart(&s.documents()[0].doc, LayerId(id)).unwrap().transform;
    assert_eq!(bounds(&s), before);
    s.execute("file.close", json!({})).unwrap();

    s.execute("layer.smartObjects.editContents", json!({"layer": id})).unwrap();
    let child = s.active_index().unwrap();
    // Undo the parent update, then save the reopened 40x40 child: parent frame must stay 20x20.
    s.set_active(0);
    assert!(s.undo());
    s.set_active(child);
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    assert_eq!(bounds(&s), before, "reopened child must remember its 2x scale after parent Undo");
    assert_eq!(smart(&s.documents()[0].doc, LayerId(id)).unwrap().transform, tr_200);

    // Saving again stays idempotent, and a Canvas Size on the reopened child preserves the 0.5 pixel scale.
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    assert_eq!(bounds(&s), before);
    s.execute("image.canvasSize", json!({"width": 80, "height": 80})).unwrap();
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    assert_eq!(bounds(&s), before, "Canvas Size on reopened 2x child must keep the artwork's parent size");

    // PSD lnk2 + SoLd smart object: resize 20x20 -> 40x40, save, close/reopen, Undo parent back to
    // PSD Linked, and save again must keep the 20x20 frame rather than shrinking by 2x.
    let mut psd_src = sized_session(100, 100);
    psd_src
        .edit("paint", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(40, 40, 60, 60), &[0.2, 0.7, 0.5, 1.0]);
            Ok(())
        })
        .unwrap();
    convert(&mut psd_src);
    let exported = photocraft_io::export(&psd_src.active().unwrap().doc, "psd", &photocraft_io::ExportOptions::default()).unwrap();
    let imported = photocraft_io::import("reopened.psd", &exported.bytes).unwrap().document;
    let mut s = crate::session();
    s.add_document(imported, None);
    let psd_id = s.documents()[0].doc.walk().into_iter().find_map(|(_, _, l)| matches!(l.content, LayerContent::Smart(_)).then_some(l.id)).unwrap();
    assert!(matches!(smart(&s.documents()[0].doc, psd_id).unwrap().source, SmartSource::Linked { .. }));
    assert!(smart(&s.documents()[0].doc, psd_id).unwrap().psd_raw.is_some());
    let psd_before = smart(&s.documents()[0].doc, psd_id).unwrap().cache.as_ref().unwrap().content_bounds();
    s.execute("layer.smartObjects.editContents", json!({"layer": psd_id.0})).unwrap();
    s.execute("image.imageSize", json!({"percent": 200})).unwrap();
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    assert_eq!(smart(&s.documents()[0].doc, psd_id).unwrap().cache.as_ref().unwrap().content_bounds(), psd_before);
    s.execute("file.close", json!({})).unwrap();
    s.execute("layer.smartObjects.editContents", json!({"layer": psd_id.0})).unwrap();
    let psd_child = s.active_index().unwrap();
    s.set_active(0);
    assert!(s.undo());
    assert!(matches!(smart(&s.documents()[0].doc, psd_id).unwrap().source, SmartSource::Linked { .. }));
    s.set_active(psd_child);
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    assert_eq!(
        smart(&s.documents()[0].doc, psd_id).unwrap().cache.as_ref().unwrap().content_bounds(),
        psd_before,
        "saving reopened 2x child after Undo back to PSD lnk2 source must preserve the 20x20 frame"
    );

    // Replace Contents (20x20 -> 40x40), Edit Contents on the 40x40 replacement, Undo parent
    // Replace Contents back to the 20x20 original (missing hash), and save must preserve the 20x20 frame.
    let mut s = sized_session(100, 100);
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(40, 40, 60, 60), &[0.5, 0.2, 0.8, 1.0]);
        Ok(())
    })
    .unwrap();
    let repl_id = convert(&mut s);
    let repl_before = smart(&s.documents()[0].doc, LayerId(repl_id)).unwrap().cache.as_ref().unwrap().content_bounds();
    let replacement = Document::with_background(
        "replacement",
        Size::new(40, 40),
        photocraft_color::ColorMode::Rgb,
        photocraft_color::SampleType::U8,
        photocraft_color::Color::rgba(0.1, 0.8, 0.4, 1.0),
    );
    let dir = tempfile::tempdir().unwrap();
    let png_path = dir.path().join("replacement-40x40.png");
    std::fs::write(&png_path, photocraft_io::export(&replacement, "png", &Default::default()).unwrap().bytes).unwrap();
    s.execute("layer.smartObjects.replaceContents", json!({"layer": repl_id, "path": png_path.to_str().unwrap()})).unwrap();
    s.execute("layer.smartObjects.editContents", json!({"layer": repl_id})).unwrap();
    let repl_child = s.active_index().unwrap();
    s.set_active(0);
    assert!(s.undo());
    s.set_active(repl_child);
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    assert_eq!(
        smart(&s.documents()[0].doc, LayerId(repl_id)).unwrap().cache.as_ref().unwrap().content_bounds(),
        repl_before,
        "saving after parent Undo across Replace Contents must preserve the 20x20 parent frame"
    );
}

#[test]
fn action_with_net_unchanged_document_records_resample_scale_step() {
    let mut s = sized_session(100, 100);
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(40, 40, 60, 60), &[0.4, 0.7, 0.2, 1.0]);
        Ok(())
    })
    .unwrap();
    let id = convert(&mut s);
    let before_bounds = smart(&s.documents()[0].doc, LayerId(id)).unwrap().cache.as_ref().unwrap().content_bounds();

    s.execute("layer.smartObjects.editContents", json!({"layer": id})).unwrap();
    let before_doc = s.active().unwrap().doc.clone();
    let before_past = s.active().unwrap().history.past_len();

    s.execute("actions.setHistory", json!({"singleState": true})).unwrap();
    crate::action_history::begin_document_history(&mut s, "ResampleAndCropBack");
    s.execute("image.imageSize", json!({"percent": 200, "resample": "nearest"})).unwrap();
    s.execute("image.crop", json!({"x": 0, "y": 0, "width": 20, "height": 20, "deleteCroppedPixels": true})).unwrap();
    assert_eq!(s.active().unwrap().doc.as_ref(), before_doc.as_ref(), "net document state matches before action");
    crate::action_history::finish_document_history(&mut s);

    assert_eq!(
        s.active().unwrap().history.past_len(),
        before_past + 1,
        "an action that changes resample_scale with an unchanged document must still record a history row"
    );
    assert_eq!(s.active().unwrap().resample_scale, [2.0, 0.0, 0.0, 2.0]);
    assert!(s.undo());
    assert_eq!(s.active().unwrap().resample_scale, crate::doc_state::IDENTITY_SCALE_MATRIX);
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    assert_eq!(
        smart(&s.documents()[0].doc, LayerId(id)).unwrap().cache.as_ref().unwrap().content_bounds(),
        before_bounds,
        "saving after undoing the action must keep the original 20x20 frame"
    );
}

#[test]
fn reopened_edit_contents_on_filesystem_link_preserves_scale_after_parent_undo() {
    let mut s = sized_session(100, 100);
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(40, 40, 60, 60), &[0.2, 0.6, 0.9, 1.0]);
        Ok(())
    })
    .unwrap();
    let id = convert(&mut s);
    let mut linked_doc = Document::new("linked", Size::new(20, 20), photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8);
    let mut surf = Surface::new(linked_doc.pixel_format());
    surf.fill_rect(Rect::new(0, 0, 20, 20), &[0.9, 0.3, 0.2, 1.0]);
    linked_doc.layers.push(Layer::new("Art", LayerContent::Raster(surf)));
    let dir = tempfile::tempdir().unwrap();
    let link_path = dir.path().join("linked-20x20.pcraft");
    std::fs::write(&link_path, encode_source(&linked_doc).unwrap()).unwrap();
    s.execute("layer.smartObjects.relinkToFile", json!({"layer": id, "path": link_path.to_str().unwrap()})).unwrap();
    assert!(matches!(smart(&s.documents()[0].doc, LayerId(id)).unwrap().source, SmartSource::Linked { .. }));
    let before = smart(&s.documents()[0].doc, LayerId(id)).unwrap().cache.as_ref().unwrap().content_bounds();

    // Canvas Size 20x20 -> 40x40 (no resampling), save, then close and reopen the 40x40 child.
    s.execute("layer.smartObjects.editContents", json!({"layer": id})).unwrap();
    s.execute("image.canvasSize", json!({"width": 40, "height": 40})).unwrap();
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    assert_eq!(smart(&s.documents()[0].doc, LayerId(id)).unwrap().cache.as_ref().unwrap().content_bounds(), before);
    assert_eq!(smart(&s.documents()[0].doc, LayerId(id)).unwrap().transform, Affine::translate(30.0, 30.0));
    s.execute("file.close", json!({})).unwrap();

    s.execute("layer.smartObjects.editContents", json!({"layer": id})).unwrap();
    let child = s.active_index().unwrap();
    s.set_active(0);
    assert!(s.undo());
    assert!(matches!(smart(&s.documents()[0].doc, LayerId(id)).unwrap().source, SmartSource::Linked { .. }));
    s.set_active(child);
    // Deny filesystem reads during commit_child: provenance must resolve without reading disk.
    s.authorize = Some(deny_contents_paths);
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    let sm = smart(&s.documents()[0].doc, LayerId(id)).unwrap();
    assert_eq!(sm.cache.as_ref().unwrap().content_bounds(), before, "reopened child after Undo to filesystem link must keep 20x20 artwork");
    assert_eq!(sm.transform, Affine::translate(30.0, 30.0));
}

#[test]
fn saving_replaced_edit_contents_after_parent_undo_ignores_prior_lineage_scale() {
    let mut s = sized_session(100, 100);
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(40, 40, 60, 60), &[0.7, 0.3, 0.5, 1.0]);
        Ok(())
    })
    .unwrap();
    let id = convert(&mut s);
    let before = smart(&s.documents()[0].doc, LayerId(id)).unwrap().cache.as_ref().unwrap().content_bounds();

    // Lineage 1: resample 20x20 -> 40x40 and save, recording the 40x40 source at 2x scale.
    s.execute("layer.smartObjects.editContents", json!({"layer": id})).unwrap();
    s.execute("image.imageSize", json!({"percent": 200})).unwrap();
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    assert_eq!(smart(&s.documents()[0].doc, LayerId(id)).unwrap().cache.as_ref().unwrap().content_bounds(), before);
    s.execute("file.close", json!({})).unwrap();

    // Replace Contents with a different 40x40 image, open it in Edit Contents (Lineage 2),
    // then Undo Replace Contents in the parent back to the recorded Lineage-1 40x40 source.
    let replacement = Document::with_background(
        "replacement",
        Size::new(40, 40),
        photocraft_color::ColorMode::Rgb,
        photocraft_color::SampleType::U8,
        photocraft_color::Color::rgba(0.1, 0.6, 0.8, 1.0),
    );
    let dir = tempfile::tempdir().unwrap();
    let png_path = dir.path().join("replacement-other-40x40.png");
    std::fs::write(&png_path, photocraft_io::export(&replacement, "png", &Default::default()).unwrap().bytes).unwrap();
    s.execute("layer.smartObjects.replaceContents", json!({"layer": id, "path": png_path.to_str().unwrap()})).unwrap();
    s.execute("layer.smartObjects.editContents", json!({"layer": id})).unwrap();
    let child = s.active_index().unwrap();
    s.set_active(0);
    assert!(s.undo());
    s.set_active(child);
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    assert_eq!(
        smart(&s.documents()[0].doc, LayerId(id)).unwrap().cache.as_ref().unwrap().content_bounds(),
        before,
        "saving from a replacement editor after parent Undo to a recorded prior lineage must preserve the 20x20 frame"
    );
}

#[test]
fn perspective_crop_in_edit_contents_tracks_resampling_only_when_resampling() {
    // Resampling Perspective Crop (20x20 quad -> 40x40 output) keeps the 20x20 parent frame.
    let mut s = sized_session(100, 100);
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(40, 40, 60, 60), &[0.2, 0.3, 0.9, 1.0]);
        Ok(())
    })
    .unwrap();
    let id = convert(&mut s);
    let bounds = |s: &Session| smart(&s.documents()[0].doc, LayerId(id)).unwrap().cache.as_ref().unwrap().content_bounds();
    let before = bounds(&s);

    s.execute("layer.smartObjects.editContents", json!({"layer": id})).unwrap();
    s.execute("image.perspectiveCrop", json!({"corners": [[0, 0], [20, 0], [20, 20], [0, 20]], "width": 40, "height": 40})).unwrap();
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    assert_eq!(bounds(&s), before, "resampling Perspective Crop must keep the parent frame size");

    s.execute("edit.undo", json!({})).unwrap();
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    assert_eq!(bounds(&s), before, "undoing Perspective Crop must restore 1:1 scale");
    assert_eq!(smart(&s.documents()[0].doc, LayerId(id)).unwrap().transform, Affine::translate(40.0, 40.0));

    // Non-resampling Perspective Crop (20x16 sub-rect, auto output size) keeps 1:1 pixel scale and centres.
    let mut s = sized_session(120, 100);
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(40, 35, 80, 65), &[0.8, 0.2, 0.1, 1.0]);
        Ok(())
    })
    .unwrap();
    let id = convert(&mut s);
    s.execute("layer.smartObjects.editContents", json!({"layer": id})).unwrap();
    s.execute("image.perspectiveCrop", json!({"corners": [[10, 5], [30, 5], [30, 21], [10, 21]]})).unwrap();
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    let sm = smart(&s.documents()[0].doc, LayerId(id)).unwrap();
    assert_eq!(sm.cache.as_ref().unwrap().content_bounds(), Rect::new(50, 42, 70, 58));
    assert_eq!(sm.transform, Affine::translate(50.0, 42.0));
}

#[test]
fn cancelling_rotations_after_anisotropic_image_size_keep_scale() {
    let mut s = sized_session(120, 120);
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(50, 50, 70, 70), &[0.6, 0.2, 0.7, 1.0]);
        Ok(())
    })
    .unwrap();
    let id = convert(&mut s);
    let before = smart(&s.documents()[0].doc, LayerId(id)).unwrap().cache.as_ref().unwrap().content_bounds();

    s.execute("layer.smartObjects.editContents", json!({"layer": id})).unwrap();
    // Non-uniform Image Size produces [2, 1] scale; save fits parent to [0.5, 1.0].
    s.execute("image.imageSize", json!({"width": 40, "height": 20})).unwrap();
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    assert_eq!(smart(&s.documents()[0].doc, LayerId(id)).unwrap().cache.as_ref().unwrap().content_bounds(), before);
    let linear_after_resize = &smart(&s.documents()[0].doc, LayerId(id)).unwrap().transform.m[..4];
    assert!((linear_after_resize[0] - 0.5).abs() < 1e-9 && (linear_after_resize[3] - 1.0).abs() < 1e-9, "got {linear_after_resize:?}");

    // Rotating +45° then -45° cancels; saving again must keep [0.5, 1.0] scale without stretching.
    s.execute("image.rotation.arbitrary", json!({"angle": 45, "direction": "cw"})).unwrap();
    s.execute("image.rotation.arbitrary", json!({"angle": 45, "direction": "ccw"})).unwrap();
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    let linear_after_turns = &smart(&s.documents()[0].doc, LayerId(id)).unwrap().transform.m[..4];
    assert!(
        (linear_after_turns[0] - 0.5).abs() < 1e-9
            && linear_after_turns[1].abs() < 1e-9
            && linear_after_turns[2].abs() < 1e-9
            && (linear_after_turns[3] - 1.0).abs() < 1e-9,
        "cancelling rotations must not stretch the parent placement: {linear_after_turns:?}"
    );
}

#[test]
fn reopening_externally_resized_linked_contents_rejects_stale_provenance() {
    let mut s = sized_session(100, 100);
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(40, 40, 60, 60), &[0.2, 0.6, 0.9, 1.0]);
        Ok(())
    })
    .unwrap();
    let id = convert(&mut s);
    let make_pcraft = |w: u32, h: u32| {
        let mut doc = Document::new("linked", Size::new(w, h), photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8);
        let mut surf = Surface::new(doc.pixel_format());
        surf.fill_rect(Rect::new(0, 0, w as i32, h as i32), &[0.9, 0.3, 0.2, 1.0]);
        doc.layers.push(Layer::new("Art", LayerContent::Raster(surf)));
        encode_source(&doc).unwrap()
    };
    let dir = tempfile::tempdir().unwrap();
    let link_path = dir.path().join("linked-external.pcraft");
    std::fs::write(&link_path, make_pcraft(20, 20)).unwrap();
    s.execute("layer.smartObjects.relinkToFile", json!({"layer": id, "path": link_path.to_str().unwrap()})).unwrap();
    let before = smart(&s.documents()[0].doc, LayerId(id)).unwrap().cache.as_ref().unwrap().content_bounds();

    // Open and close without saving, caching 20x20 provenance under the linked source key.
    s.execute("layer.smartObjects.editContents", json!({"layer": id})).unwrap();
    s.execute("file.close", json!({})).unwrap();

    // Resize the linked file on disk to 40x40 before the parent refreshes (sm.source_size stays 20x20).
    std::fs::write(&link_path, make_pcraft(40, 40)).unwrap();
    s.execute("layer.smartObjects.editContents", json!({"layer": id})).unwrap();
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    let sm = smart(&s.documents()[0].doc, LayerId(id)).unwrap();
    assert_eq!(sm.cache.as_ref().unwrap().content_bounds(), before, "externally resized linked file must fit the existing 20x20 parent frame");
    assert!((sm.transform.m[0] - 0.5).abs() < 1e-9 && (sm.transform.m[3] - 0.5).abs() < 1e-9, "got {:?}", sm.transform);
}

#[test]
fn anisotropic_image_size_then_30_degree_rotation_uses_inverse_column_norms() {
    let expected_kx = 1.75_f64;
    let expected_ky = 1.1875_f64.sqrt();
    for save_between in [false, true] {
        let mut s = sized_session(160, 160);
        s.edit("paint", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(70, 70, 90, 90), &[0.6, 0.2, 0.7, 1.0]);
            Ok(())
        })
        .unwrap();
        let id = convert(&mut s);
        s.execute("layer.smartObjects.editContents", json!({"layer": id})).unwrap();
        // diag(0.5, 2.0): 20x20 -> 10x40, then rotate 30° CCW.
        s.execute("image.imageSize", json!({"width": 10, "height": 40})).unwrap();
        if save_between {
            s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
        }
        s.execute("image.rotation.arbitrary", json!({"angle": 30, "direction": "ccw"})).unwrap();
        let child_size = s.active().unwrap().doc.size;
        s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
        let sm = smart(&s.documents()[0].doc, LayerId(id)).unwrap();
        assert!(
            (sm.transform.m[0] - expected_kx).abs() < 1e-6
                && sm.transform.m[1].abs() < 1e-9
                && sm.transform.m[2].abs() < 1e-9
                && (sm.transform.m[3] - expected_ky).abs() < 1e-6,
            "save_between={save_between}: expected inverse column norms [{expected_kx}, {expected_ky}], got {:?}",
            &sm.transform.m[..4]
        );
        let bounds = sm.cache.as_ref().unwrap().content_bounds();
        let expected_w = f64::from(child_size.width) * expected_kx;
        let expected_h = f64::from(child_size.height) * expected_ky;
        assert!(
            (f64::from(bounds.width()) - expected_w).abs() <= 2.0 && (f64::from(bounds.height()) - expected_h).abs() <= 2.0,
            "save_between={save_between}: bounds {bounds:?} should match ~{expected_w:.1}x{expected_h:.1}"
        );
    }
}

#[test]
fn saving_identical_pcraft_bytes_at_different_scales_survives_parent_undo() {
    let mut s = sized_session(100, 100);
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(40, 40, 60, 60), &[0.8, 0.2, 0.1, 1.0]);
        Ok(())
    })
    .unwrap();
    let id = convert(&mut s);
    let before = smart(&s.documents()[0].doc, LayerId(id)).unwrap().cache.as_ref().unwrap().content_bounds();

    // Resample 2x (40x40) then Canvas Size back to 20x20: uniform color yields identical .pcraft bytes.
    s.execute("layer.smartObjects.editContents", json!({"layer": id})).unwrap();
    let child = s.active_index().unwrap();
    s.execute("image.imageSize", json!({"percent": 200})).unwrap();
    s.execute("image.canvasSize", json!({"width": 20, "height": 20})).unwrap();
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    let shrunk = Rect::new(45, 45, 55, 55);
    assert_eq!(smart(&s.documents()[0].doc, LayerId(id)).unwrap().cache.as_ref().unwrap().content_bounds(), shrunk);

    // Undo in parent restores the original 20x20 placement with identical bytes; re-saving must still shrink to 10x10.
    s.set_active(0);
    assert!(s.undo());
    assert_eq!(smart(&s.documents()[0].doc, LayerId(id)).unwrap().cache.as_ref().unwrap().content_bounds(), before);
    s.set_active(child);
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    let sm = smart(&s.documents()[0].doc, LayerId(id)).unwrap();
    assert_eq!(sm.cache.as_ref().unwrap().content_bounds(), shrunk, "re-saving identical bytes after parent Undo must still apply 0.5x scale");
    assert!((sm.transform.m[0] - 0.5).abs() < 1e-9 && (sm.transform.m[3] - 0.5).abs() < 1e-9, "got {:?}", sm.transform);

    // Saving again without Undo must be idempotent (no double-shrink).
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    let sm2 = smart(&s.documents()[0].doc, LayerId(id)).unwrap();
    assert_eq!(sm2.cache.as_ref().unwrap().content_bounds(), shrunk);
    assert!((sm2.transform.m[0] - 0.5).abs() < 1e-9 && (sm2.transform.m[3] - 0.5).abs() < 1e-9, "got {:?}", sm2.transform);

    // Undo in parent and Move the restored 20x20 layer by (+10, -5): translation must not lose
    // the original 1x source version identity for either a 2x save or an undone 1x save.
    s.set_active(0);
    assert!(s.undo()); // Undo idempotent save
    assert!(s.undo()); // Undo second shrink save -> restores original 20x20 placement
    s.execute("layer.translate", json!({"layer": id, "dx": 10, "dy": -5})).unwrap();
    let moved_before = Rect::new(50, 35, 70, 55);
    assert_eq!(smart(&s.documents()[0].doc, LayerId(id)).unwrap().cache.as_ref().unwrap().content_bounds(), moved_before);

    // Save at 2x: shrinks moved 20x20 frame to 10x10 centred at the moved position.
    s.set_active(child);
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    let moved_shrunk = Rect::new(55, 40, 65, 50);
    let sm3 = smart(&s.documents()[0].doc, LayerId(id)).unwrap();
    assert_eq!(sm3.cache.as_ref().unwrap().content_bounds(), moved_shrunk, "saving 2x after parent Undo+Move must shrink centred at moved bounds");
    assert!((sm3.transform.m[0] - 0.5).abs() < 1e-9 && (sm3.transform.m[3] - 0.5).abs() < 1e-9, "got {:?}", sm3.transform);

    // Undo parent back to moved 20x20, undo child back to 1x, and save: must keep moved 20x20 (not double to 40x40).
    s.set_active(0);
    assert!(s.undo());
    assert_eq!(smart(&s.documents()[0].doc, LayerId(id)).unwrap().cache.as_ref().unwrap().content_bounds(), moved_before);
    s.set_active(child);
    assert!(s.undo()); // Undo Canvas Size
    assert!(s.undo()); // Undo Image Size -> child back at 1x
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    let sm4 = smart(&s.documents()[0].doc, LayerId(id)).unwrap();
    assert_eq!(sm4.cache.as_ref().unwrap().content_bounds(), moved_before, "saving 1x onto moved 1x instance must keep 20x20 bounds");
    assert!((sm4.transform.m[0] - 1.0).abs() < 1e-9 && (sm4.transform.m[3] - 1.0).abs() < 1e-9, "got {:?}", sm4.transform);
}

#[test]
fn embed_all_linked_clears_prior_lineage_scale_for_reopened_child() {
    let mut s = sized_session(100, 100);
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(40, 40, 60, 60), &[0.8, 0.2, 0.1, 1.0]);
        Ok(())
    })
    .unwrap();
    let id = convert(&mut s);
    let before = smart(&s.documents()[0].doc, LayerId(id)).unwrap().cache.as_ref().unwrap().content_bounds();

    // Lineage 1: resample 2x then Canvas Size back to 20x20, save (recording hash at scale 2), close.
    s.execute("layer.smartObjects.editContents", json!({"layer": id})).unwrap();
    s.execute("image.imageSize", json!({"percent": 200})).unwrap();
    s.execute("image.canvasSize", json!({"width": 20, "height": 20})).unwrap();
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    s.execute("file.close", json!({})).unwrap();

    // Export -> Relink to File -> Embed All Linked (re-embedding identical bytes under the same
    // contents_id) must start a fresh lineage, so reopening Edit Contents, undoing parent back to
    // original 20x20, and saving preserves the 20x20 frame.
    let dir = tempfile::tempdir().unwrap();
    let link_path = dir.path().join("embed-all.pcraft");
    s.execute("layer.smartObjects.exportContents", json!({"layer": id, "path": link_path.to_str().unwrap()})).unwrap();
    s.execute("layer.smartObjects.relinkToFile", json!({"layer": id, "path": link_path.to_str().unwrap()})).unwrap();
    s.execute("layer.smartObjects.embedAllLinked", json!({})).unwrap();
    s.execute("layer.smartObjects.editContents", json!({"layer": id})).unwrap();
    let child = s.active_index().unwrap();
    s.set_active(0);
    assert!(s.undo()); // Undo Embed All Linked
    assert!(s.undo()); // Undo Relink to File
    assert!(s.undo()); // Undo Update Smart Objects -> original 20x20 placement
    assert_eq!(smart(&s.documents()[0].doc, LayerId(id)).unwrap().cache.as_ref().unwrap().content_bounds(), before);
    s.set_active(child);
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    assert_eq!(
        smart(&s.documents()[0].doc, LayerId(id)).unwrap().cache.as_ref().unwrap().content_bounds(),
        before,
        "embedAllLinked must clear stale hash provenance so saving an unchanged reopened child keeps the 20x20 frame"
    );
}

#[test]
fn save_contents_leaves_a_separate_contents_file_unsaved() {
    let mut s = session(8);
    paint(&mut s);
    convert(&mut s);
    let parent = s.active_mut().unwrap();
    parent.saved_revision = parent.revision;
    s.execute("layer.smartObjects.editContents", json!({})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    // Without a file of their own, the parent is the only place to save to.
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    assert!(!s.active().unwrap().is_dirty());
    s.active_mut().unwrap().path = Some("contents.psd".into());
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    assert!(s.active().unwrap().is_dirty(), "the contents' own file was not written");
    s.set_active(0);
    assert!(s.active().unwrap().is_dirty(), "the parent holds the edits");
}

#[test]
fn edit_contents_updates_the_parent() {
    let mut s = session(8);
    paint(&mut s);
    let id = convert(&mut s);
    let before = flat(&s);
    let r = s.execute("layer.smartObjects.editContents", json!({})).unwrap();
    let child = r["document"].as_u64().unwrap() as usize;
    assert_eq!(s.active_index(), Some(child));
    assert!(s.is_enabled("layer.smartObjects.saveContents"));
    // Paint the nested document's layer solid red.
    s.edit("paint", |doc, _| {
        let l = &mut doc.layers[0];
        let b = Rect::new(0, 0, 46, 33);
        l.surface_mut().unwrap().fill_rect(b, &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    assert!(!s.active().unwrap().is_dirty());
    s.set_active(0);
    let after = flat(&s);
    assert_eq!(after[(20 * W + 10) as usize], [1.0, 0.0, 0.0, 1.0]);
    assert_ne!(after, before);
    s.undo();
    assert_eq!(flat(&s), before, "the update is one undoable step in the parent");
    s.redo();
    // Editing the same smart object again switches to the open document, no second copy.
    let open = s.documents().len();
    let again = s.execute("layer.smartObjects.editContents", json!({})).unwrap();
    assert_eq!((again["document"].as_u64(), s.active_index(), s.documents().len()), (Some(child as u64), Some(child), open));
    // Closing an edited contents document without saving discards the edits (#17250): the "No"
    // of the save prompt closes it with `file.close`, as does every spelling of discard.
    s.set_active(0);
    let revision = s.active().unwrap().revision;
    for close in [json!({}), json!({"save": "discard"}), json!({"save": false})] {
        let child = s.execute("layer.smartObjects.editContents", json!({})).unwrap()["document"].as_u64().unwrap() as usize;
        s.edit("paint2", |doc, _| {
            doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(0, 0, 46, 33), &[0.0, 0.0, 1.0, 1.0]);
            Ok(())
        })
        .unwrap();
        let mut p = close.clone();
        p["document"] = json!(child);
        s.execute("file.close", p).unwrap();
        assert!(s.smart_links.is_empty(), "{close}");
        s.set_active(0);
        assert_eq!(flat(&s)[(20 * W + 10) as usize], [1.0, 0.0, 0.0, 1.0], "{close}: the smart object keeps its saved contents");
        assert_eq!(s.active().unwrap().revision, revision, "{close}: no Edit Contents step in the parent");
    }
    let d = s.active().unwrap();
    assert!(matches!(d.doc.layer(LayerId(id)).unwrap().content, LayerContent::Smart(_)));
}

#[test]
fn rasterize_and_via_copy() {
    let mut s = session(8);
    paint(&mut s);
    convert(&mut s);
    s.execute("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    let blurred = flat(&s);
    // Via copy: an independent smart object above.
    let copy = s.execute("layer.smartObjects.newSmartObjectViaCopy", json!({})).unwrap()["layer"].as_u64().unwrap();
    assert_eq!(s.active().unwrap().active_layer, Some(LayerId(copy)));
    s.execute("layer.smartFilter.setParams", json!({"params": {"radius": 8}})).unwrap();
    let d = s.active().unwrap();
    let n_smart = d.doc.walk().iter().filter(|(_, _, l)| matches!(l.content, LayerContent::Smart(_))).count();
    assert_eq!(n_smart, 2);
    s.execute("edit.undo", json!({})).unwrap();
    s.execute("edit.undo", json!({})).unwrap();
    s.execute("layer.smartObjects.rasterize", json!({})).unwrap();
    let d = s.active().unwrap();
    assert!(matches!(d.doc.layer(d.active_layer.unwrap()).unwrap().content, LayerContent::Raster(_)));
    assert!(max_diff(&flat(&s), &blurred) <= 1.0 / 255.0 + 1e-6);
    assert!(!s.is_enabled("layer.smartObjects.rasterize"));
}

#[test]
fn pcraft_round_trip_keeps_live_smart_objects() {
    for depth in [8, 16] {
        let mut s = session(depth);
        paint(&mut s);
        convert(&mut s);
        s.execute("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 30, "height": 30})).unwrap();
        s.execute("filter.noise.addNoise", json!({"amount": 20, "seed": 3})).unwrap();
        s.execute("layer.smartFilter.blendingOptions", json!({"opacity": 0.5, "blend": "screen"})).unwrap();
        let doc = s.active().unwrap().doc.clone();
        let bytes = photocraft_format::save_to_bytes(&doc, &Default::default()).unwrap();
        let back = photocraft_format::load_from_bytes(&bytes).unwrap();
        let id = s.active().unwrap().active_layer.unwrap();
        let (a, b) = (smart(&doc, id).unwrap(), smart(&back, id).unwrap());
        assert_eq!(a, b, "depth {depth}");
        assert_eq!(b.smart_filters.len(), 2);
        assert!(b.filter_mask.is_some());
        // Still live after loading: re-editing works and matches a fresh render.
        let mut s2 = crate::session();
        s2.add_document(back, None);
        s2.select_layer(id).unwrap();
        s2.execute("layer.smartFilter.setVisible", json!({"index": 1, "visible": false})).unwrap();
        s.execute("layer.smartFilter.setVisible", json!({"index": 1, "visible": false})).unwrap();
        assert_eq!(flat(&s2), flat(&s));
    }
}

#[test]
fn psd_placed_layer_renders_from_lnk2_data() {
    // A PNG embedded the way Photoshop stores placed files: a global lnk2 block keyed by uuid.
    let mut inner = Document::with_background(
        "in",
        Size::new(10, 8),
        photocraft_color::ColorMode::Rgb,
        photocraft_color::SampleType::U8,
        photocraft_color::Color::rgba(0.0, 1.0, 0.0, 1.0),
    );
    inner.layers[0].surface_mut().unwrap().fill_rect(Rect::new(0, 0, 5, 8), &[1.0, 0.0, 0.0, 1.0]);
    let png = photocraft_io::export(&inner, "png", &Default::default()).unwrap().bytes;
    let lnk2 = photocraft_io::linked::encode_linked_file(&photocraft_io::linked::LinkedFile { uuid: "uuid-1".into(), file_name: "in.png".into(), bytes: png });
    let mut s = session(8);
    s.edit("place", |doc, active| {
        doc.metadata.psd_global_blocks.push((*b"8BIM", *b"lnk2", Arc::new(lnk2)));
        // Photoshop's rendering (deliberately different, to see the re-render happen).
        let mut cache = Surface::new(doc.pixel_format());
        cache.fill_rect(Rect::new(20, 10, 40, 26), &[0.0, 0.0, 1.0, 1.0]);
        let mut sm = SmartObject::new(SmartSource::Linked { path: "uuid-1".into() }, Affine { m: [2.0, 0.0, 0.0, 2.0, 20.0, 10.0] }, Some(cache));
        sm.psd_raw = Some(Arc::new(vec![1, 2, 3]));
        let mut l = Layer::new("placed", LayerContent::Smart(sm));
        l.psd_blocks.push((*b"SoLd", Arc::new(vec![1, 2, 3])));
        *active = Some(doc.insert_above(*active, l));
        Ok(())
    })
    .unwrap();
    // Nothing re-renders until something changes (PSD round trips stay byte-stable).
    assert_eq!(active_smart(&s).cache.unwrap().rgba(25, 12), [0.0, 0.0, 1.0, 1.0]);
    s.execute("filter.other.offset", json!({"horizontal": 0})).unwrap();
    let c = active_smart(&s).cache.unwrap();
    assert_eq!(c.rgba(23, 15), [1.0, 0.0, 0.0, 1.0], "left half red, from the source");
    assert_eq!(c.rgba(37, 15), [0.0, 1.0, 0.0, 1.0]);
    assert!(active_smart(&s).psd_raw.is_some(), "filters alone keep the placed-layer block");
    // The lnk2 file is embedded in the document already: there is nothing to embed (#18653).
    assert!(!s.is_enabled("layer.smartObjects.convertToEmbedded"));
}

#[test]
fn export_replace_and_linked_contents() {
    let dir = std::env::temp_dir().join(format!("pcraft-smart-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = session(8);
    paint(&mut s);
    convert(&mut s);
    let out = dir.join("contents.pcraft");
    let r = s.execute("layer.smartObjects.exportContents", json!({"path": out.to_str().unwrap()})).unwrap();
    assert!(photocraft_format::is_pcraft(&std::fs::read(&out).unwrap()));
    assert_eq!(r["converted"], false);
    // Another extension exports the contents in that format.
    for (ext, magic) in [("png", &b"\x89PNG"[..]), ("jpeg", &b"\xFF\xD8\xFF"[..]), ("psd", &b"8BPS"[..])] {
        let other = dir.join(format!("contents.{ext}"));
        let r = s.execute("layer.smartObjects.exportContents", json!({"path": other.to_str().unwrap()})).unwrap();
        assert_eq!(r["converted"], true, "{ext}");
        assert!(std::fs::read(&other).unwrap().starts_with(magic), "{ext}");
    }
    let bad = dir.join("contents.nope");
    assert!(s.execute("layer.smartObjects.exportContents", json!({"path": bad.to_str().unwrap()})).is_err());
    // Replace with a flat PNG.
    let png_doc = Document::with_background(
        "p",
        Size::new(4, 4),
        photocraft_color::ColorMode::Rgb,
        photocraft_color::SampleType::U8,
        photocraft_color::Color::rgba(1.0, 1.0, 0.0, 1.0),
    );
    let png = dir.join("yellow.png");
    std::fs::write(&png, photocraft_io::export(&png_doc, "png", &Default::default()).unwrap().bytes).unwrap();
    let r = s.execute("layer.smartObjects.replaceContents", json!({"path": png.to_str().unwrap()})).unwrap();
    let sm = active_smart(&s);
    // #11529: the new contents fill the frame the layer had (46 × 33 px at -6, 5) instead of
    // keeping the 1:1 placement, which drew a 4 × 4 px square in its top-left corner. Photoshop
    // fills the frame and the frame is the object's, so this expectation changed with the bug:
    // per-axis here, a square having another shape than the frame, and the warning says so.
    assert_eq!(sm.transform.m, [11.5, 0.0, 0.0, 8.25, -6.0, 5.0], "scaled onto the frame on both axes");
    let doc = s.active().unwrap().doc.clone();
    let [x0, y0, x1, y1] = source_box(&doc, &sm).unwrap();
    let p = placement(&sm);
    let (a, b) = (p.apply(x0, y0), p.apply(x1, y1));
    assert_eq!((a.0, a.1, b.0, b.1), (-6.0, 5.0, 40.0, 38.0), "the replacement fills the 46 × 33 px frame it replaces, corner for corner");
    assert_eq!(
        r["warnings"],
        json!(["layer \"Layer 1\": the new contents are 4 × 4 px and the frame they replace is 46 × 33 px, so they are stretched to fill the frame"]),
        "a shape the frame doesn't share is reported: {r}"
    );
    assert!(s.execute("layer.smartObjects.replaceContents", json!({})).is_err());
    // Linked: write out, edit the file, update.
    let linked = dir.join("linked.png");
    s.execute("layer.smartObjects.convertToLinked", json!({"path": linked.to_str().unwrap()})).unwrap();
    assert!(matches!(active_smart(&s).source, SmartSource::Linked { .. }));
    let mut red = png_doc.clone();
    let rb = red.bounds();
    red.layers[0].surface_mut().unwrap().fill_rect(rb, &[1.0, 0.0, 0.0, 1.0]);
    std::fs::write(&linked, photocraft_io::export(&red, "png", &Default::default()).unwrap().bytes).unwrap();
    s.execute("layer.smartObjects.updateAllModifiedContent", json!({})).unwrap();
    // The red file is read with the placement the replace gave it, so it covers the fitted box.
    assert_eq!(active_smart(&s).cache.unwrap().rgba(4, 20), [1.0, 0.0, 0.0, 1.0]);
    s.execute("layer.smartObjects.convertToEmbedded", json!({})).unwrap();
    std::fs::remove_dir_all(&dir).ok();
    // Missing linked file: re-rendering fails cleanly and changes nothing.
    s.execute("layer.smartObjects.relinkToFile", json!({"path": dir.join("gone.png").to_str().unwrap()})).unwrap_err();
    assert!(matches!(active_smart(&s).source, SmartSource::Embedded { .. }));
}

#[test]
fn commands_are_registered_with_catalog_ids() {
    crate::install().unwrap();
    for id in [
        "layer.smartObjects.convertToSmartObject",
        "filter.convertForSmartFilters",
        "layer.smartObjects.newSmartObjectViaCopy",
        "layer.smartObjects.rasterize",
        "layer.smartObjects.editContents",
        "layer.smartObjects.resetTransform",
        "layer.smartObjects.replaceContents",
        "layer.smartObjects.exportContents",
        "layer.smartObjects.updateModifiedContent",
        "layer.smartObjects.updateAllModifiedContent",
        "layer.smartObjects.convertToEmbedded",
        "layer.smartObjects.convertToLinked",
        "layer.smartObjects.relinkToFile",
        "layer.smartFilter.disableSmartFilters",
        "layer.smartFilter.clearSmartFilters",
        "layer.smartFilter.blendingOptions",
        "layer.smartFilter.deleteFilterMask",
        "layer.smartFilter.disableFilterMask",
    ] {
        let spec = crate::commands::find(id).unwrap_or_else(|| panic!("{id}"));
        assert!(!spec.menu.is_empty(), "{id}");
    }
    let s = crate::session();
    assert!(!s.is_enabled("layer.smartObjects.convertToSmartObject"));
    assert!(!s.is_enabled("layer.smartObjects.editContents"));
}

#[test]
fn smart_filter_blur_repeats_the_canvas_edge_like_a_layer_filter() {
    for depth in [8, 32] {
        let fill_canvas = |s: &mut Session| {
            s.edit("setup", |doc, active| {
                let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
                let fmt = surf.format();
                let r = Rect::new(0, 0, W, H);
                let mut data = Vec::new();
                for y in r.y0..r.y1 {
                    for x in r.x0..r.x1 {
                        let v = if (x / 8 + y / 8) % 2 == 0 { 0.2 } else { 0.9 };
                        data.extend(photocraft_raster::from_rgba(&fmt, [v, 0.5, 1.0 - v, 1.0]));
                    }
                }
                surf.write_region(r, &data);
                Ok(())
            })
            .unwrap();
        };
        let mut layer = session(depth);
        fill_canvas(&mut layer);
        layer.execute("filter.blur.gaussianBlur", json!({"radius": 4})).unwrap();
        let mut smart = session(depth);
        fill_canvas(&mut smart);
        convert(&mut smart);
        smart.execute("filter.blur.gaussianBlur", json!({"radius": 4})).unwrap();
        let (a, b) = (flat(&layer), flat(&smart));
        // The corner stays opaque (no transparency fades in from outside the canvas).
        assert!((b[0][3] - 1.0).abs() < 1e-3, "corner alpha {}", b[0][3]);
        assert!(max_diff(&a, &b) < 2.0 / 255.0, "smart re-render matches the layer filter ({depth}-bit)");
    }
}

/// A distorted smart object keeps its fourth corner: through Edit Contents → Save (which
/// re-renders from the source) the placement and the rendered corners don't move.
#[test]
fn distort_survives_edit_contents() {
    let mut s = session(8);
    paint(&mut s);
    let id = convert(&mut s);
    let r = active_smart(&s).cache.unwrap().content_bounds();
    let (x0, y0, x1, y1) = (r.x0, r.y0, r.x1, r.y1);
    // Distort: only the bottom-right corner moves (in by 12, up by 8): not a parallelogram.
    let quad = json!([[x0, y0], [x1, y0], [x1 - 12, y1 - 8], [x0, y1]]);
    s.execute("edit.transform", json!({"layer": id, "rect": [x0, y0, x1, y1], "quad": quad})).unwrap();
    let placed = active_smart(&s);
    assert!(placed.perspective.is_some(), "Distort keeps a projective placement");
    let before = flat(&s);
    s.execute("layer.smartObjects.editContents", json!({})).unwrap();
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    s.set_active(0);
    assert_eq!(active_smart(&s).perspective, placed.perspective, "the placement survives the save");
    assert!(mean_diff(&before, &flat(&s)) < 0.01, "the re-render matches the distorted look");
    // The bottom-right of the original frame is now empty: the corner really moved in.
    let sm = active_smart(&s);
    let c = sm.cache.as_ref().unwrap();
    assert_eq!(c.rgba(x1 - 2, y1 - 2)[3], 0.0, "no pixels where the corner used to be");
}

/// Warp handles on a distorted smart object sit on its four distorted corners (the warp is mapped
/// through the full projective placement, not its affine approximation), and warping it keeps the
/// Distort placement.
#[test]
fn warp_on_a_distorted_smart_object_follows_the_corners() {
    let mut s = session(8);
    paint(&mut s);
    let id = convert(&mut s);
    let r = active_smart(&s).cache.unwrap().content_bounds();
    let (x0, y0, x1, y1) = (f64::from(r.x0), f64::from(r.y0), f64::from(r.x1), f64::from(r.y1));
    let quad = [[x0, y0], [x1, y0], [x1 - 12.0, y1 - 8.0], [x0, y1]];
    s.execute("edit.transform", json!({"layer": id, "rect": [x0, y0, x1, y1], "quad": quad})).unwrap();
    let mut sm = active_smart(&s);
    let h = placement(&sm);
    let inv = h.inverse().unwrap();
    let src: Vec<(f64, f64)> = quad.iter().map(|p| inv.apply(p[0], p[1])).collect();
    let b = src.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)]);
    sm.warp = Some(photocraft_geom::warp::Warp::custom(photocraft_geom::warp::BezierMesh::identity(b, 1, 1), b));
    let layer = Layer::new("w", LayerContent::Smart(sm));
    let doc_warp = crate::warp_cmds::smart_warp_doc_space(&layer).unwrap();
    let pts = doc_warp.mesh.unwrap().points;
    for (q, i) in quad.iter().zip([0usize, 3, 15, 12]) {
        let p = pts[i];
        assert!((p[0] - q[0]).abs() < 1e-6 && (p[1] - q[1]).abs() < 1e-6, "corner {i}: {p:?} vs {q:?}");
    }
    // Warping the distorted smart object works and keeps its projective placement.
    let before = active_smart(&s).perspective;
    assert!(before.is_some());
    s.execute("edit.transform.warp", json!({"style": "arc", "bend": 30})).unwrap();
    let after = active_smart(&s);
    assert!(after.warp.is_some());
    assert_eq!(after.perspective, before);
}

/// A `mesh` whose points are exactly the placement leaves a sheared smart object unchanged: its
/// knots span the contents, not the bounding frame of the warp box seen from the contents (#4113).
#[test]
fn identity_mesh_on_a_skewed_smart_object_changes_nothing() {
    let mut s = session(8);
    paint(&mut s);
    let id = convert(&mut s);
    let r = active_smart(&s).cache.unwrap().content_bounds();
    let (x0, y0, x1, y1) = (f64::from(r.x0), f64::from(r.y0), f64::from(r.x1), f64::from(r.y1));
    let quad = [[x0, y0], [x1, y0 + 10.0], [x1, y1 + 10.0], [x0, y1]];
    s.execute("edit.transform", json!({"layer": id, "rect": [x0, y0, x1, y1], "quad": quad})).unwrap();
    let before = flat(&s);
    let sm = active_smart(&s);
    let (h, b) = (placement(&sm), crate::smart_cmds::source_box(&s.active().unwrap().doc, &sm).unwrap());
    let place = |u: f64, v: f64| {
        let (x, y) = h.apply(b[0] + u * (b[2] - b[0]), b[1] + v * (b[3] - b[1]));
        [x, y]
    };
    let mesh = photocraft_geom::warp::BezierMesh::fit(&place, vec![0.0, 1.0], vec![0.0, 0.25, 1.0]);
    let rect = [x0, y0, x1, y1 + 10.0];
    s.execute("layer.smartObjects.warp", json!({"layer": id, "style": "custom", "rect": rect, "mesh": mesh})).unwrap();
    // In source space the stored warp leaves every point where it was.
    let w = active_smart(&s).warp.unwrap();
    for (u, v) in [(0.0, 0.0), (1.0, 0.0), (0.5, 0.3), (0.0, 1.0), (1.0, 1.0)] {
        let (x, y) = (b[0] + u * (b[2] - b[0]), b[1] + v * (b[3] - b[1]));
        let (wx, wy) = w.map(x, y);
        assert!((wx - x).abs() < 0.05 && (wy - y).abs() < 0.05, "({x}, {y}) -> ({wx}, {wy})");
    }
    // A warped smart object samples with the warp's smooth kernel (#17577), not the placement's
    // bicubic, so the pixels differ by that alone (about 0.012); half a pixel off is about 0.06.
    assert!(mean_diff(&before, &flat(&s)) < 0.02, "mean diff {}", mean_diff(&before, &flat(&s)));
}

/// A 200 x 150 smart object on a 500 x 500 canvas, placed by `quad` (where its corners go).
fn placed_smart(quad: [[f64; 2]; 4]) -> (Session, u64) {
    placed_smart_of(quad, false)
}

/// [`placed_smart`] with a filled rectangle or, `cut`, an octagon, whose box has transparent corners.
fn placed_smart_of(quad: [[f64; 2]; 4], cut: bool) -> (Session, u64) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 500, "height": 500})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surf.fill_rect(Rect::new(150, 150, 350, 300), &[0.0, 0.4, 0.8, 1.0]);
        surf.fill_rect(Rect::new(150, 150, 250, 225), &[0.9, 0.2, 0.1, 1.0]);
        for i in (0..50).filter(|_| cut) {
            for y in [150 + i, 299 - i] {
                surf.fill_rect(Rect::new(150, y, 200 - i, y + 1), &[0.0; 4]);
                surf.fill_rect(Rect::new(300 + i, y, 350, y + 1), &[0.0; 4]);
            }
        }
        Ok(())
    })
    .unwrap();
    let id = convert(&mut s);
    s.execute("edit.transform", json!({"layer": id, "rect": [150, 150, 350, 300], "quad": quad})).unwrap();
    (s, id)
}

/// The placements a warp has to keep (#27072): rotated, skewed, Distort, Perspective (a strong one too) and flipped.
fn warp_placements() -> Vec<(&'static str, [[f64; 2]; 4])> {
    let turned = |degrees: f64| {
        let (sin, cos) = degrees.to_radians().sin_cos();
        [[-100.0, -75.0], [100.0, -75.0], [100.0, 75.0], [-100.0, 75.0]].map(|[x, y]| [250.0 + cos * x - sin * y, 225.0 + sin * x + cos * y])
    };
    vec![
        ("rotated", turned(20.0)),
        ("rotated by 45 degrees", turned(45.0)),
        ("skewed", [[190.0, 150.0], [390.0, 150.0], [350.0, 300.0], [150.0, 300.0]]),
        ("distorted", [[150.0, 150.0], [350.0, 180.0], [320.0, 340.0], [170.0, 290.0]]),
        ("perspective", [[180.0, 150.0], [320.0, 150.0], [350.0, 300.0], [150.0, 300.0]]),
        ("strong perspective", [[230.0, 150.0], [270.0, 150.0], [390.0, 300.0], [110.0, 300.0]]),
        ("flipped", [[350.0, 150.0], [150.0, 150.0], [150.0, 300.0], [350.0, 300.0]]),
    ]
}

/// The document warp Warp mode opens on: a plain grid over the upright box of the smart object's render.
fn opened_warp(s: &Session) -> photocraft_geom::warp::Warp {
    let r = active_smart(s).cache.unwrap().content_bounds();
    let b = [f64::from(r.x0), f64::from(r.y0), f64::from(r.x1), f64::from(r.y1)];
    photocraft_geom::warp::Warp::custom(photocraft_geom::warp::BezierMesh::identity(b, 1, 1), b)
}

fn commit_warp(s: &mut Session, id: u64, w: &photocraft_geom::warp::Warp) -> Value {
    s.execute("edit.transform.warp", json!({"layer": id, "rect": w.bounds, "warp": w})).unwrap()
}

fn edge_shift(a: Rect, b: Rect) -> i32 {
    [a.x0 - b.x0, a.y0 - b.y0, a.x1 - b.x1, a.y1 - b.y1].into_iter().map(i32::abs).max().unwrap_or(0)
}

/// A warp that moves one point of the grid by a pixel leaves a placed smart object where it was, and so does a
/// cylinder that bends nothing much: the placement is kept, not cancelled (#27072).
#[test]
fn a_tiny_warp_keeps_the_placement_of_a_smart_object() {
    for (name, quad) in warp_placements() {
        let (mut s, id) = placed_smart(quad);
        // Where the corners were put; the bounds of the picture itself also hold a faint fringe past slanted edges.
        let [x, y] = [0, 1].map(|axis| quad.map(|p| p[axis]));
        let ends = |v: [f64; 4]| [v.into_iter().fold(f64::MAX, f64::min), v.into_iter().fold(f64::MIN, f64::max)].map(|e| e.round() as i32);
        let ([x0, x1], [y0, y1]) = (ends(x), ends(y));
        let (before, bounds) = (flat(&s), Rect::new(x0, y0, x1, y1));
        let mut w = opened_warp(&s);
        w.mesh.as_mut().unwrap().points[5][0] += 1.0;
        commit_warp(&mut s, id, &w);
        let after = active_smart(&s).cache.unwrap().content_bounds();
        assert!(edge_shift(bounds, after) <= 1, "{name}: {bounds:?} became {after:?}");
        let diff = mean_diff(&before, &flat(&s));
        assert!(diff < 0.005, "{name}: the picture changed by {diff}");
        s.execute("edit.undo", json!({})).unwrap();

        let b = w.bounds;
        let cylinder = photocraft_geom::warp::Warp::cylinder(&[b[0], b[3], b[2], b[1], 0.0, 0.0, 0.01], b).unwrap();
        // What the cylinder does to the placed picture, as the preview shows it.
        let (mut shown, mut got) = ([f64::MAX, f64::MIN], [f64::MAX, f64::MIN]);
        commit_warp(&mut s, id, &cylinder);
        let sm = active_smart(&s);
        let (place, stored) = (placement(&sm), sm.warp.clone().unwrap());
        let c = crate::smart_cmds::source_box(&s.active().unwrap().doc, &sm).unwrap();
        for i in 0..=20 {
            for j in 0..=20 {
                let p = [c[0] + (c[2] - c[0]) * f64::from(i) / 20.0, c[1] + (c[3] - c[1]) * f64::from(j) / 20.0];
                let d = place.apply(p[0], p[1]);
                let want = cylinder.map(d.0, d.1);
                let q = stored.map(p[0], p[1]);
                let is = place.apply(q.0, q.1);
                assert!((want.0 - is.0).hypot(want.1 - is.1) < 1.0, "{name}: the cylinder sends {p:?} to {is:?}, the preview to {want:?}");
                shown = [shown[0].min(want.0), shown[1].max(want.0)];
                got = [got[0].min(is.0), got[1].max(is.0)];
            }
        }
        assert!((shown[0] - got[0]).abs() < 1.0 && (shown[1] - got[1]).abs() < 1.0, "{name}: {got:?} for {shown:?}");
    }
}

/// Warp opened again on a placed smart object shows the grid as it was left; confirming it untouched changes nothing,
/// and a tiny further edit moves the picture no more than that (#27072).
#[test]
fn a_warp_on_a_placed_smart_object_opens_again_as_it_was_left() {
    // Points of a 1 x 1 and of a 3 x 3 grid; of the finer one those over the contents, as the others move no pixel.
    // With transparent corners, the box Warp opens on is smaller than the placed box of the contents.
    let cases = warp_placements().into_iter().flat_map(|p| [(p, 1, [5usize, 10, 3], false), (p, 1, [5, 10, 3], true), (p, 3, [33, 46, 55], false)]);
    for ((name, quad), n, points, cut) in cases {
        let (mut s, id) = placed_smart_of(quad, cut);
        let mut left = opened_warp(&s);
        left.mesh = Some(photocraft_geom::warp::BezierMesh::identity(left.bounds, n, n));
        for (i, d) in points.into_iter().zip([[25.0, 10.0], [-15.0, 20.0], [12.0, -18.0]]) {
            let p = &mut left.mesh.as_mut().unwrap().points[i];
            *p = [p[0] + d[0], p[1] + d[1]];
        }
        commit_warp(&mut s, id, &left);
        let (before, stored) = (flat(&s), active_smart(&s).warp);
        let reopen = |s: &Session| {
            let doc = &s.active().unwrap().doc;
            crate::warp_cmds::smart_warp_to_edit(doc, doc.layer(LayerId(id)).unwrap()).unwrap()
        };
        let shown = reopen(&s);
        let (a, b) = (left.mesh.as_ref().unwrap(), shown.mesh.as_ref().unwrap());
        assert_eq!((a.nx(), a.ny()), (b.nx(), b.ny()), "{name}: the grid has as many lines");
        let worst = a.points.iter().zip(&b.points).map(|(p, q)| (p[0] - q[0]).hypot(p[1] - q[1])).fold(0.0, f64::max);
        assert_eq!(left.bounds, shown.bounds, "{name}: over the box it was made on");
        // The points were moved by up to 27 px. Those past the contents of a strong perspective are the least certain.
        assert!(worst < 5.0, "{name}: a point of the grid is {worst} px off");

        let steps = s.active().unwrap().history.past_len();
        assert_eq!(commit_warp(&mut s, id, &shown)["changed"], false, "{name}");
        assert_eq!((active_smart(&s).warp, s.active().unwrap().history.past_len()), (stored, steps), "{name}: untouched");

        let mut nudged = shown.clone();
        nudged.mesh.as_mut().unwrap().points[5][0] += 0.5;
        assert_eq!(commit_warp(&mut s, id, &nudged)["changed"], true, "{name}");
        let diff = mean_diff(&before, &flat(&s));
        assert!(diff < 0.01, "{name}: a second commit changed the picture by {diff}");
    }
}

/// A point of the grid made a corner moves nothing, but is kept like any other edit of a placed smart object's warp.
#[test]
fn a_corner_point_on_a_placed_smart_object_opens_again_as_one() {
    for (name, quad) in warp_placements() {
        let (mut s, id) = placed_smart(quad);
        let mut left = opened_warp(&s);
        left.mesh = Some(photocraft_geom::warp::BezierMesh::identity(left.bounds, 2, 2));
        left.mesh.as_mut().unwrap().points[24][0] += 12.0;
        commit_warp(&mut s, id, &left);
        let reopen = |s: &Session| {
            let doc = &s.active().unwrap().doc;
            crate::warp_cmds::smart_warp_to_edit(doc, doc.layer(LayerId(id)).unwrap()).unwrap()
        };
        let corner = reopen(&s).with_converted_anchor(24).unwrap();
        assert_eq!(commit_warp(&mut s, id, &corner)["changed"], true, "{name}: an edit");
        let shown = reopen(&s);
        assert!(shown.is_corner(24), "{name}: {:?}", shown.corners);
        assert_eq!(commit_warp(&mut s, id, &shown)["changed"], false, "{name}: untouched");
        commit_warp(&mut s, id, &shown.with_converted_anchor(24).unwrap());
        assert!(!reopen(&s).is_corner(24), "{name}: smooth again");

        // Replace Contents rebases the warp onto the new contents: the corner point is kept.
        commit_warp(&mut s, id, &corner);
        let other = Document::with_background(
            "p",
            Size::new(100, 75),
            photocraft_color::ColorMode::Rgb,
            photocraft_color::SampleType::U8,
            photocraft_color::Color::rgba(1.0, 1.0, 0.0, 1.0),
        );
        let bytes = photocraft_io::export(&other, "png", &Default::default()).unwrap().bytes;
        super::replace_contents_bytes(&mut s, LayerId(id), "other.png", bytes).unwrap();
        assert!(!active_smart(&s).warp.unwrap().corners.is_empty(), "{name}: the stored warp keeps its corner point");
        assert!(reopen(&s).is_corner(24), "{name}: a corner point after Replace Contents");
    }
}

/// A placement and a warp in the units of a PSD record that stores twice the contents' pixel size (#27064) open the same
/// grid, also where only the far part of the contents tells it: the contents are measured in those units too (#27072).
#[test]
fn a_warp_stored_at_another_size_opens_again_as_left() {
    let (mut s, id) = placed_smart(warp_placements()[0].1);
    let mut left = opened_warp(&s);
    left.mesh = Some(photocraft_geom::warp::BezierMesh::identity(left.bounds, 3, 3));
    left.mesh.as_mut().unwrap().points[76][0] += 20.0;
    commit_warp(&mut s, id, &left);
    let before = flat(&s);
    let exported = photocraft_io::export(&s.active().unwrap().doc, "psd", &Default::default()).unwrap();
    let imported = photocraft_io::import("stored.psd", &exported.bytes).unwrap().document;
    let raw = imported.walk().into_iter().find_map(|(_, _, l)| if let LayerContent::Smart(sm) = &l.content { sm.psd_raw.clone() } else { None }).unwrap();
    let (w, h) = photocraft_io::smart_map::stored_size(&photocraft_io::smart_map::parse_sold(&raw).unwrap().descriptor).unwrap();
    s.edit("stored size", |doc, _| {
        let LayerContent::Smart(sm) = &mut doc.layer_mut(LayerId(id)).unwrap().content else { panic!("smart") };
        sm.psd_raw = photocraft_io::smart_map::rebase_sold_size(&raw, (2.0 * w, 2.0 * h)).map(std::sync::Arc::new);
        sm.transform.m[..4].iter_mut().for_each(|v| *v /= 2.0);
        let warp = sm.warp.as_mut().unwrap();
        warp.bounds = warp.bounds.map(|v| 2.0 * v);
        warp.mesh.as_mut().unwrap().points.iter_mut().flatten().for_each(|v| *v *= 2.0);
        Ok(())
    })
    .unwrap();
    let doc = &s.active().unwrap().doc;
    let shown = crate::warp_cmds::smart_warp_to_edit(doc, doc.layer(LayerId(id)).unwrap()).unwrap();
    assert_eq!(shown.bounds, left.bounds);
    let (a, b) = (left.mesh.as_ref().unwrap(), shown.mesh.as_ref().unwrap());
    assert_eq!((a.nx(), a.ny()), (b.nx(), b.ny()), "the grid has as many lines");
    let (p, q) = (a.points[76], b.points[76]);
    assert!((p[0] - q[0]).hypot(p[1] - q[1]) < 5.0, "the moved point opens at {q:?}, left at {p:?}");

    let mut nudged = shown.clone();
    nudged.mesh.as_mut().unwrap().points[76][0] += 0.5;
    assert_eq!(commit_warp(&mut s, id, &nudged)["changed"], true);
    assert!(mean_diff(&before, &flat(&s)) < 0.01, "a second commit keeps the picture");
}

/// Warp opened again on a flipped smart object still shows a change that lies in one narrow patch, and opens over a box
/// that isn't on whole pixels (#27072).
#[test]
fn a_narrow_patch_and_a_fractional_box_open_again_as_left() {
    let flipped = [[350.0, 150.0], [150.0, 150.0], [150.0, 300.0], [350.0, 300.0]];
    let (mut s, id) = placed_smart(flipped);
    let b = [149.25, 150.5, 350.75, 300.25];
    let knots = vec![0.0, 0.45, 0.46, 1.0];
    let flat_grid = |u: f64, v: f64| [b[0] + u * (b[2] - b[0]), b[1] + v * (b[3] - b[1])];
    let mut mesh = photocraft_geom::warp::BezierMesh::fit(&flat_grid, knots.clone(), knots);
    mesh.points[4 * 10 + 4][0] += 32.0;
    let left = photocraft_geom::warp::Warp::custom(mesh, b);
    commit_warp(&mut s, id, &left);
    let doc = &s.active().unwrap().doc;
    let shown = crate::warp_cmds::smart_warp_to_edit(doc, doc.layer(LayerId(id)).unwrap()).unwrap();
    assert!(shown.bounds.iter().zip(b).all(|(p, q)| (p - q).abs() < 1e-3), "{:?} for {b:?}", shown.bounds);
    let [x, y] = flat_grid(0.455, 0.455);
    let (want, got) = (left.map(x, y), shown.map(x, y));
    assert!(want.0 - x > 3.0, "the patch moves its middle");
    assert!((want.0 - got.0).hypot(want.1 - got.1) < 1.0, "{got:?} for {want:?}");
}

/// A smart filter that spreads the pixels (a blur) doesn't move the box a first warp opened on: Warp mode opens a smart
/// object on its pixels without the filters, so reopened over a turn by exactly 45 degrees, where the stored box doesn't
/// tell the box, it opens on that one (#27072).
#[test]
fn a_blurred_smart_object_turned_by_45_degrees_opens_again_over_the_box_of_its_unfiltered_pixels() {
    let (_, quad) = warp_placements().into_iter().find(|(name, _)| name.contains("45")).unwrap();
    let (mut s, id) = placed_smart_of(quad, true);
    s.execute("filter.blur.gaussianBlur", json!({"radius": 8})).unwrap();
    let sm = active_smart(&s);
    assert!(!sm.smart_filters.is_empty());
    let unfiltered = crate::smart_cmds::render_below_filter(&s.active().unwrap().doc, &sm, 0).unwrap().unwrap().content_bounds();
    assert_ne!(sm.cache.as_ref().unwrap().content_bounds(), unfiltered, "the blur spreads the pixels");
    let b = [unfiltered.x0, unfiltered.y0, unfiltered.x1, unfiltered.y1].map(f64::from);
    let mut left = photocraft_geom::warp::Warp::custom(photocraft_geom::warp::BezierMesh::identity(b, 1, 1), b);
    left.mesh.as_mut().unwrap().points[5][0] += 10.0;
    commit_warp(&mut s, id, &left);
    let doc = &s.active().unwrap().doc;
    let shown = crate::warp_cmds::smart_warp_to_edit(doc, doc.layer(LayerId(id)).unwrap()).unwrap();
    assert_eq!(shown.bounds, left.bounds);
}

fn convert_to_layers(s: &mut Session) -> Value {
    s.execute("layer.smartObjects.convertToLayers", json!({})).unwrap()
}

fn active_layer(s: &Session) -> Layer {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().clone()
}

#[test]
fn convert_to_layers_round_trips_a_layer_at_every_depth() {
    for depth in DEPTHS {
        let mut s = session(depth);
        paint(&mut s);
        let id = s.active().unwrap().active_layer.unwrap();
        s.edit("props", |doc, _| {
            let l = doc.layer_mut(id).unwrap();
            l.name = "Sky".into();
            l.opacity = 0.6;
            l.blend = BlendMode::Multiply;
            Ok(())
        })
        .unwrap();
        let before = flat(&s);
        convert(&mut s);
        let smart = flat(&s);
        let r = convert_to_layers(&mut s);
        assert_eq!(r["group"], false, "one layer replaces the smart object");
        let l = active_layer(&s);
        assert_eq!(l.id.0, r["layer"].as_u64().unwrap());
        assert!(matches!(&l.content, LayerContent::Raster(px) if px.format() == s.active().unwrap().doc.pixel_format()), "depth {depth}");
        assert_eq!((l.name.as_str(), l.blend), ("Sky", BlendMode::Multiply));
        assert!((l.opacity - 0.6).abs() < 1e-6);
        assert_eq!(max_diff(&flat(&s), &before), 0.0, "depth {depth}: whole-pixel placement is exact");
        s.undo();
        assert!(matches!(active_layer(&s).content, LayerContent::Smart(_)), "one undoable step");
        assert_eq!(flat(&s), smart);
    }
}

#[test]
fn convert_to_layers_brings_the_contents_patterns_into_the_document() {
    let mut s = session(8);
    s.execute("layer.newFillLayer.pattern", json!({"pattern": "Bricks"})).unwrap();
    let before = flat(&s);
    let pattern_id = s.active().unwrap().doc.patterns[0].id.clone();
    convert(&mut s);
    // As if the smart object had been placed from another file: only its contents own the pattern.
    s.edit("drop patterns", |doc, _| {
        doc.patterns.clear();
        Ok(())
    })
    .unwrap();
    assert!(max_diff(&flat(&s), &before) < 1e-6, "the smart object renders from its own contents");
    convert_to_layers(&mut s);
    assert!(s.active().unwrap().doc.patterns.iter().any(|p| p.id == pattern_id), "the pattern resource reaches the document");
    assert!(max_diff(&flat(&s), &before) < 1e-6, "the unpacked fill keeps its pattern");
    s.undo();
    assert!(s.active().unwrap().doc.patterns.is_empty(), "undo removes the imported pattern");
}

#[test]
fn convert_to_layers_unpacks_several_layers_into_a_group_with_the_smart_layers_properties() {
    let mut s = session(8);
    paint(&mut s);
    let id = convert(&mut s);
    s.execute("layer.setProps", json!({"layer": id, "name": "Placed", "opacity": 0.5})).unwrap();
    // A second layer inside the contents (Edit Contents, then save).
    let child = s.execute("layer.smartObjects.editContents", json!({})).unwrap()["document"].as_u64().unwrap() as usize;
    s.execute("layer.new.layer", json!({"name": "Top"})).unwrap();
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(2, 2, 8, 8), &[0.0, 0.0, 1.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
    s.execute("file.close", json!({})).unwrap();
    assert_ne!(s.active_index(), Some(child));
    s.execute("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 1})).unwrap();
    // Without the filters, the smart object looks exactly like the unpacked group.
    s.execute("layer.smartFilter.disableSmartFilters", json!({})).unwrap();
    let before = flat(&s);
    let r = convert_to_layers(&mut s);
    assert_eq!((r["group"].as_bool(), r["discardedSmartFilters"].as_u64()), (Some(true), Some(2)));
    let g = active_layer(&s);
    assert_eq!((g.name.as_str(), g.blend), ("Placed - Smart Object Group", BlendMode::Normal), "named after the smart object, isolated");
    assert!((g.opacity - 0.5).abs() < 1e-6);
    let names: Vec<_> = g.children().unwrap().iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names.last(), Some(&"Top"));
    assert_eq!(names.len(), 2);
    assert!(max_diff(&flat(&s), &before) <= 1.0 / 255.0 + 1e-6);
    assert!(!s.is_enabled("layer.smartObjects.convertToLayers"), "a group isn't a smart object");
}

#[test]
fn convert_to_layers_moves_a_smart_layer_mask_onto_its_one_layer() {
    let mut s = session(16);
    paint(&mut s);
    convert(&mut s);
    s.execute("layer.layerMask.hideAll", json!({})).unwrap();
    let before = flat(&s);
    assert!(!convert_to_layers(&mut s)["group"].as_bool().unwrap(), "the mask folds into the one pixel layer (#18467)");
    let l = active_layer(&s);
    assert!(l.mask.is_some() && matches!(l.content, LayerContent::Raster(_)));
    assert_eq!(max_diff(&flat(&s), &before), 0.0);
}

/// #9753: a smart object isolates its contents, so a knockout inside it stops at its bottom.
/// Folded into the parent stack, it would punch through the layers beneath to the Background; a
/// group keeps the look, as Photoshop's Convert to Layers does. The group takes the smart object's
/// blend mode and opacity, and without a knockout the one layer still folds as before.
#[test]
fn convert_to_layers_keeps_a_knockout_inside_a_group() {
    let fill = |s: &mut Session, r: Rect, rgba: [f32; 4]| {
        s.edit("paint", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(r, &rgba);
            Ok(())
        })
        .unwrap();
    };
    for knockout in ["none", "shallow", "deep"] {
        for (blend, mode, opacity) in [("normal", BlendMode::Normal, 1.0), ("multiply", BlendMode::Multiply, 0.6)] {
            let case = format!("{knockout}, {blend} at {opacity}");
            let mut s = crate::session();
            s.execute("file.new", json!({"width": W, "height": H})).unwrap();
            fill(&mut s, Rect::new(0, 0, W, H), [0.0, 0.0, 1.0, 1.0]);
            s.execute("layer.new.layer", json!({})).unwrap();
            fill(&mut s, Rect::new(0, 0, W, H), [1.0, 1.0, 0.0, 1.0]);
            s.execute("layer.new.layer", json!({})).unwrap();
            fill(&mut s, Rect::new(10, 10, 30, 30), [1.0, 0.0, 0.0, 1.0]);
            s.execute("layer.layerStyle.blendingOptions", json!({"knockout": knockout, "fillOpacity": 50})).unwrap();
            let id = convert(&mut s);
            s.execute("layer.setProps", json!({"layer": id, "blend": blend, "opacity": opacity})).unwrap();
            let before = flat(&s);
            let r = convert_to_layers(&mut s);
            let g = active_layer(&s);
            assert!(max_diff(&flat(&s), &before) <= 1.0 / 255.0 + 1e-6, "{case}: the look is kept");
            assert_eq!(g.blend, mode, "{case}");
            if knockout == "none" {
                // Fill opacity on the one layer folds into it unchanged, as before #9753.
                assert_eq!(r["group"], false, "{case}: folds into one layer");
                assert!((g.opacity - opacity).abs() < 1e-6, "{case}: opacity {}", g.opacity);
                continue;
            }
            assert_eq!(r["group"], true, "{case}: the contents stay isolated");
            assert!((g.opacity - opacity).abs() < 1e-6, "{case}: the group's opacity {}", g.opacity);
            assert_eq!(g.children().unwrap()[0].advanced.knockout.name(), knockout, "{case}: the knockout setting survives");
        }
    }
}

#[test]
fn convert_to_layers_applies_the_placement() {
    let mut s = session(8);
    paint(&mut s);
    let id = convert(&mut s);
    s.execute("edit.transform", json!({"layer": id, "matrix": [0.5, 0, 0, 0.5, 10.25, 3]})).unwrap();
    let before = flat(&s);
    convert_to_layers(&mut s);
    let l = active_layer(&s);
    assert!(matches!(l.content, LayerContent::Raster(_)));
    assert!(mean_diff(&flat(&s), &before) < 2e-3, "{}", mean_diff(&flat(&s), &before));
    // Distort keeps the projective placement for pixels.
    let mut s = session(8);
    paint(&mut s);
    let id = convert(&mut s);
    s.execute("edit.transform", json!({"layer": id, "quad": [[0, 0], [30, 0], [36, 30], [-4, 30]]})).unwrap();
    let before = flat(&s);
    convert_to_layers(&mut s);
    assert!(mean_diff(&flat(&s), &before) < 2e-3);
}

#[test]
fn convert_to_layers_rejects_what_it_cannot_unpack() {
    let mut s = session(8);
    assert!(!s.is_enabled("layer.smartObjects.convertToLayers"));
    assert!(s.execute("layer.smartObjects.convertToLayers", json!({})).is_err());
    paint(&mut s);
    let raster = s.active().unwrap().active_layer.unwrap().0;
    let id = convert(&mut s);
    // Bad targets fail without panicking: a pixel layer, a missing layer.
    for p in [json!({"layer": raster}), json!({"layer": u64::MAX})] {
        assert!(s.execute("layer.smartObjects.convertToLayers", p).is_err());
    }
    // A warp can't be applied to the unpacked layers: an error, and the document is unchanged.
    s.execute("edit.transform.warp", json!({"layer": id, "style": "arc", "bend": 30})).unwrap();
    let steps = s.active().unwrap().history.entries().len();
    assert!(s.execute("layer.smartObjects.convertToLayers", json!({})).is_err());
    assert_eq!(s.active().unwrap().history.entries().len(), steps);
}

#[test]
fn convert_to_layers_conforms_the_contents_to_the_document_mode_and_depth() {
    let mut s = session(8);
    paint(&mut s);
    convert(&mut s);
    // The contents stay 8-bit RGB while the document becomes 16-bit grayscale.
    s.execute("image.mode.bits16", json!({})).unwrap();
    s.execute("image.mode.grayscale", json!({})).unwrap();
    convert_to_layers(&mut s);
    let fmt = s.active().unwrap().doc.pixel_format();
    assert!(matches!(&active_layer(&s).content, LayerContent::Raster(px) if px.format().mode == fmt.mode && px.format().sample == fmt.sample));
}

fn deny_contents_paths(cmd: &str, p: &Value) -> Result<()> {
    if matches!(cmd, "layer.smartObjects.editContents" | "layer.smartObjects.convertToLayers" | "layer.smartObjects.saveContents") && p.get("path").is_some() {
        return Err(other(format!("source path refused: {cmd}: {}", p["path"])));
    }
    Ok(())
}

#[test]
fn automation_smart_contents_accepts_memory_sources_and_explicit_targets() {
    for (depth, psd_uuid) in [(8, false), (16, true), (32, false)] {
        let mut s = session(depth);
        paint(&mut s);
        let id = convert(&mut s);
        if psd_uuid {
            s.edit("PSD source", |doc, _| {
                let SmartSource::Embedded { file_name, bytes } = smart(doc, LayerId(id))?.source.clone() else { panic!() };
                let linked = photocraft_io::linked::LinkedFile { uuid: "embedded-id".into(), file_name, bytes: bytes.to_vec() };
                doc.metadata.psd_global_blocks.push((*b"8BIM", *b"lnk2", Arc::new(photocraft_io::linked::encode_linked_file(&linked))));
                smart_mut(doc, LayerId(id))?.source = SmartSource::Linked { path: linked.uuid };
                Ok(())
            })
            .unwrap();
        }
        // An explicit smart-object target must work while a pixel layer is selected.
        let raster = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
        s.authorize = Some(deny_contents_paths);
        let child = s.execute("layer.smartObjects.editContents", json!({"layer": id})).unwrap()["document"].as_u64().unwrap() as usize;
        assert_eq!(s.active().unwrap().doc.depth.bits(), depth as u32);
        assert!(s.active().unwrap().path.is_none());
        assert_eq!(s.documents()[0].active_layer, Some(LayerId(raster)));
        s.close(child).unwrap();
        let r = s.execute("layer.smartObjects.convertToLayers", json!({"layer": id})).unwrap();
        assert!(matches!(s.active().unwrap().doc.layer(LayerId(r["layer"].as_u64().unwrap())).unwrap().content, LayerContent::Raster(_)));
    }
}

fn contents_file() -> std::path::PathBuf {
    let doc = Document::with_background(
        "source",
        Size::new(4, 4),
        photocraft_doc::ColorMode::Rgb,
        photocraft_doc::SampleType::U8,
        photocraft_color::Color::rgb(1.0, 0.0, 0.0),
    );
    let path = std::env::temp_dir().join(format!("pcraft-contents-{}-{}.pcraft", std::process::id(), doc.id.0));
    std::fs::write(&path, encode_source(&doc).unwrap()).unwrap();
    path
}

#[test]
fn automation_smart_contents_refuses_disk_sources_before_changes() {
    let path = contents_file();
    let source_bytes = std::fs::read(&path).unwrap();
    for cmd in ["layer.smartObjects.editContents", "layer.smartObjects.convertToLayers"] {
        let mut s = session(8);
        paint(&mut s);
        let id = convert(&mut s);
        let sibling = s
            .edit("linked sources", |doc, _| {
                let source = SmartSource::Linked { path: path.to_string_lossy().into_owned() };
                smart_mut(doc, LayerId(id))?.source = source.clone();
                let mut cache = Surface::new(doc.pixel_format());
                cache.fill_rect(Rect::new(0, 0, 4, 4), &[0.0, 0.0, 1.0, 1.0]);
                let sibling = Layer::new("linked sibling", LayerContent::Smart(SmartObject::new(source, Affine::IDENTITY, Some(cache))));
                let sid = sibling.id;
                doc.layers.insert(0, sibling);
                Ok(sid)
            })
            .unwrap();
        s.authorize = Some(deny_contents_paths);
        let before = s.active().unwrap().doc.clone();
        let revision = s.active().unwrap().revision;
        let history = s.active().unwrap().history.entries().len();
        let error = s.execute(cmd, json!({"layer": id})).unwrap_err().to_string();
        // The error Debug-quotes the path (doubled backslashes on Windows), so match its file name.
        assert!(error.contains("source path refused") && error.contains(path.file_name().unwrap().to_str().unwrap()), "{error}");
        assert!(Arc::ptr_eq(&before, &s.active().unwrap().doc));
        assert_eq!((s.documents().len(), s.active().unwrap().revision, s.active().unwrap().history.entries().len()), (1, revision, history));

        // Human commands retain their linked-file behavior. Returning to an already-open child
        // reads no source, and saving it updates only its parent layer, never a linked sibling.
        s.authorize = None;
        let r = s.execute(cmd, json!({"layer": id})).unwrap();
        if cmd.ends_with("editContents") {
            let child = r["document"].as_u64().unwrap() as usize;
            s.set_active(0);
            s.authorize = Some(deny_contents_paths);
            let again = s.execute(cmd, json!({"layer": id})).unwrap();
            assert_eq!(again["document"], r["document"]);
            assert_eq!(s.documents().len(), 2);
            s.execute("image.adjustments.invert", json!({})).unwrap();
            s.execute("layer.smartObjects.saveContents", json!({})).unwrap();
            assert!(!s.active().unwrap().is_dirty());
            let parent = &s.documents()[0].doc;
            assert!(matches!(smart(parent, LayerId(id)).unwrap().source, SmartSource::Embedded { .. }));
            assert_eq!(smart(parent, sibling).unwrap().cache.as_ref().unwrap().rgba(1, 1), [0.0, 0.0, 1.0, 1.0]);
            s.close(child).unwrap();
        } else {
            assert_eq!(s.active().unwrap().doc.layer(LayerId(r["layer"].as_u64().unwrap())).unwrap().surface().unwrap().rgba(-5, 6), [1.0, 0.0, 0.0, 1.0]);
        }
    }
    assert_eq!(std::fs::read(&path).unwrap(), source_bytes, "committing contents does not overwrite the linked file");
    std::fs::remove_file(path).unwrap();
}

#[test]
fn automation_smart_contents_checks_nested_reads_at_nontrivial_placements() {
    let path = contents_file();
    for (scale, psd_uuid, allowed) in [(1.0, false, true), (1.5, false, false), (1.5, true, true)] {
        let mut inner = Document::new("inner", Size::new(4, 4), photocraft_doc::ColorMode::Rgb, photocraft_doc::SampleType::U8);
        let source_path = if psd_uuid {
            let linked =
                photocraft_io::linked::LinkedFile { uuid: "nested-id".into(), file_name: "source.pcraft".into(), bytes: std::fs::read(&path).unwrap() };
            inner.metadata.psd_global_blocks.push((*b"8BIM", *b"lnk2", Arc::new(photocraft_io::linked::encode_linked_file(&linked))));
            linked.uuid
        } else {
            path.to_string_lossy().into_owned()
        };
        let mut cache = Surface::new(inner.pixel_format());
        cache.fill_rect(Rect::new(0, 0, 4, 4), &[0.0, 0.0, 1.0, 1.0]);
        let nested =
            Layer::new("nested", LayerContent::Smart(SmartObject::new(SmartSource::Linked { path: source_path }, Affine::IDENTITY, Some(cache.clone()))));
        inner.layers.push(Layer::group("group", vec![nested]));
        let mut parent = Document::new("parent", Size::new(8, 8), inner.mode, inner.depth);
        parent.layers.push(Layer::new(
            "outer",
            LayerContent::Smart(SmartObject::new(
                SmartSource::Embedded { file_name: "inner.pcraft".into(), bytes: Arc::new(encode_source(&inner).unwrap()) },
                Affine { m: [scale, 0.0, 0.0, scale, 0.0, 0.0] },
                Some(cache),
            )),
        ));
        let mut s = crate::session();
        s.add_document(parent, None);
        s.authorize = Some(deny_contents_paths);
        let before = s.active().unwrap().doc.clone();
        let r = s.execute("layer.smartObjects.convertToLayers", json!({}));
        if !allowed {
            assert!(r.unwrap_err().to_string().contains("source path refused"));
            assert!(Arc::ptr_eq(&before, &s.active().unwrap().doc));
            assert_eq!(s.active().unwrap().revision, 1);
        } else {
            r.unwrap();
            let sm = s
                .active()
                .unwrap()
                .doc
                .walk()
                .into_iter()
                .find_map(|(_, _, l)| match &l.content {
                    LayerContent::Smart(sm) => Some(sm),
                    _ => None,
                })
                .unwrap();
            assert_eq!(sm.cache.as_ref().unwrap().rgba(1, 1), if psd_uuid { [1.0, 0.0, 0.0, 1.0] } else { [0.0, 0.0, 1.0, 1.0] });
        }
    }
    std::fs::remove_file(path).unwrap();
}

#[test]
fn automation_smart_contents_malformed_embedded_sources_leave_documents_unchanged() {
    for cmd in ["layer.smartObjects.editContents", "layer.smartObjects.convertToLayers"] {
        let mut s = session(8);
        paint(&mut s);
        let id = convert(&mut s);
        s.edit("bad source", |doc, _| {
            smart_mut(doc, LayerId(id))?.source = SmartSource::Embedded { file_name: "broken.psd".into(), bytes: Arc::new(b"8BPS".to_vec()) };
            Ok(())
        })
        .unwrap();
        s.authorize = Some(deny_contents_paths);
        let before = s.active().unwrap().doc.clone();
        let revision = s.active().unwrap().revision;
        assert!(s.execute(cmd, json!({})).is_err());
        assert!(Arc::ptr_eq(&before, &s.active().unwrap().doc));
        assert_eq!((s.documents().len(), s.active().unwrap().revision), (1, revision));
    }
}

#[test]
fn inspect_reports_the_smart_source() {
    // A PSD placed layer: its file in the global `lnk2` block, the layer linked to its uuid.
    let inner = Document::with_background(
        "in",
        Size::new(4, 4),
        photocraft_color::ColorMode::Rgb,
        photocraft_color::SampleType::U8,
        photocraft_color::Color::rgba(0.0, 1.0, 0.0, 1.0),
    );
    let png = photocraft_io::export(&inner, "png", &Default::default()).unwrap().bytes;
    let lnk2 = photocraft_io::linked::encode_linked_file(&photocraft_io::linked::LinkedFile { uuid: "uuid-1".into(), file_name: "in.png".into(), bytes: png });
    let mut s = session(8);
    s.edit("place", |doc, active| {
        doc.metadata.psd_global_blocks.push((*b"8BIM", *b"lnk2", Arc::new(lnk2)));
        let sm = SmartObject::new(SmartSource::Linked { path: "uuid-1".into() }, Affine::IDENTITY, None);
        *active = Some(doc.insert_above(*active, Layer::new("front", LayerContent::Smart(sm))));
        Ok(())
    })
    .unwrap();
    let source = |s: &Session| crate::inspect::layer(s.active().unwrap().doc.layer(s.active().unwrap().active_layer.unwrap()).unwrap())["smartSource"].clone();
    let front = source(&s);
    assert_eq!(front, json!({"kind": "linked", "path": "uuid-1"}));
    // The document's info knows the file is embedded in the PSD (a `liFD` item) and says so,
    // with its file name; the uuid stays its key.
    let info = crate::inspect::document(s.active().unwrap());
    assert_eq!(info["layers"][0]["smartSource"], json!({"kind": "embedded", "fileName": "in.png", "uuid": "uuid-1"}));
    // A duplicate shares the file; New Smart Object via Copy gets its own.
    s.execute("layer.duplicate", json!({})).unwrap();
    assert_eq!(source(&s), front, "a duplicate shares its source");
    s.execute("layer.smartObjects.newSmartObjectViaCopy", json!({})).unwrap();
    assert_eq!(source(&s), json!({"kind": "embedded", "fileName": "in.png"}), "via copy embeds its own");

    let mut s = session(8);
    paint(&mut s);
    convert(&mut s);
    assert_eq!(source(&s)["kind"], "embedded");
    assert!(source(&s)["fileName"].is_string());
}

#[test]
fn displace_smart_filter_reads_its_map_path_on_re_render() {
    let dir = std::env::temp_dir().join(format!("pcraft-displace-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // A white map displaces by the full scale; mid-grey would not move anything.
    let white = Document::with_background(
        "map",
        Size::new(W as u32, H as u32),
        photocraft_color::ColorMode::Rgb,
        photocraft_color::SampleType::U8,
        photocraft_color::Color::rgba(1.0, 1.0, 1.0, 1.0),
    );
    let map = dir.join("white.png");
    std::fs::write(&map, photocraft_io::export(&white, "png", &Default::default()).unwrap().bytes).unwrap();
    for depth in DEPTHS {
        let mut s = session(depth);
        paint(&mut s);
        convert(&mut s);
        let before = flat(&s);
        s.execute("filter.distort.displace", json!({"horizontal": 8, "vertical": 8, "mapPath": map.to_str().unwrap()})).unwrap();
        assert!(max_diff(&before, &flat(&s)) > 0.1, "the smart filter displaced the pixels at {depth}-bit");
        // A later re-render (here: hide and show the filter) reads the map again.
        s.execute("layer.smartFilter.setVisible", json!({"index": 0, "visible": false})).unwrap();
        assert_eq!(max_diff(&before, &flat(&s)), 0.0, "hidden at {depth}-bit");
        s.execute("layer.smartFilter.setVisible", json!({"index": 0, "visible": true})).unwrap();
        assert!(max_diff(&before, &flat(&s)) > 0.1, "shown again at {depth}-bit");
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// Clouds and Difference Clouds on a smart object are smart filters, as in Photoshop, and keep
/// the colours they were drawn with: re-rendering after the colours change gives the same clouds.
#[test]
fn clouds_on_a_smart_object_are_smart_filters_with_their_colours() {
    for depth in DEPTHS {
        let mut s = session(depth);
        paint(&mut s);
        s.execute("filter.convertForSmartFilters", json!({})).unwrap();
        s.tools.foreground = [1.0, 0.0, 0.0, 1.0];
        s.tools.background = [0.0, 0.0, 1.0, 1.0];
        s.execute("filter.render.clouds", json!({"seed": 5})).unwrap();
        s.execute("filter.render.differenceClouds", json!({"seed": 9})).unwrap();
        let sm = active_smart(&s);
        let commands: Vec<&str> = sm.smart_filters.iter().map(|f| f.command.as_str()).collect();
        assert_eq!(commands, ["filter.render.clouds", "filter.render.differenceClouds"]);
        assert_eq!(sm.smart_filters[0].params["foreground"], json!([1.0, 0.0, 0.0, 1.0]));
        assert_eq!(sm.smart_filters[1].params["background"], json!([0.0, 0.0, 1.0, 1.0]));
        // Red-to-blue clouds, and their difference, have no green: they fill the object (painted
        // from (-6, 5) to (40, 38)) over the white background.
        let rendered = flat(&s);
        let object: Vec<[f32; 4]> = (5..38).flat_map(|y| (0..40).map(move |x| (y * W + x) as usize)).map(|i| rendered[i]).collect();
        assert!(object.iter().all(|p| p[1] < 0.02), "depth {depth}");
        assert!(max_diff(&object, &vec![object[0]; object.len()]) > 0.05, "the clouds vary");
        s.tools.foreground = [0.0, 1.0, 0.0, 1.0];
        s.execute("layer.smartFilter.setParams", json!({"index": 1, "params": {"seed": 9}})).unwrap();
        assert!(max_diff(&flat(&s), &rendered) < 1e-6, "depth {depth}: same params, same clouds");
        s.undo();
        s.undo();
        assert_eq!(active_smart(&s).smart_filters.len(), 1);
    }
}

/// Render filters on a smart object work within the object, as in Photoshop (and as PSD stores
/// them): Lens Flare's centre is a fraction of the object's bounds, not of the canvas.
#[test]
fn lens_flare_centres_on_the_smart_object() {
    let mut s = session(8);
    let block = Rect::new(32, 24, W, H);
    s.edit("setup", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let px = photocraft_raster::from_rgba(&fmt, [0.1, 0.1, 0.1, 1.0]);
        surf.write_region(block, &px.repeat((block.width() * block.height()) as usize));
        Ok(())
    })
    .unwrap();
    convert(&mut s);
    s.execute("filter.render.lensFlare", json!({"centerX": 0.5, "centerY": 0.5, "lens": "prime105"})).unwrap();
    // The centre of the brightest pixels inside the object (the canvas around it is white).
    let px = flat(&s);
    let inside: Vec<(i32, i32, f32)> =
        (block.y0..block.y1).flat_map(|y| (block.x0..block.x1).map(move |x| (x, y))).map(|(x, y)| (x, y, px[(y * W + x) as usize][1])).collect();
    let peak = inside.iter().map(|p| p.2).fold(0.0, f32::max);
    let core: Vec<_> = inside.iter().filter(|p| p.2 >= peak - 0.02).collect();
    let (x, y) = (core.iter().map(|p| p.0).sum::<i32>() / core.len() as i32, core.iter().map(|p| p.1).sum::<i32>() / core.len() as i32);
    assert!((x - 48).abs() <= 1 && (y - 36).abs() <= 1, "flare at {x},{y}, the object's centre is 48,36");
}

/// Moving a smart object moves its Clouds and Fibers with it: the pattern is anchored at the
/// object, not at the canvas, so re-rendering after the move doesn't change the texture.
#[test]
fn clouds_and_fibers_move_with_the_smart_object() {
    for (command, params) in [("filter.render.clouds", json!({"seed": 3})), ("filter.render.fibers", json!({"seed": 3}))] {
        let mut s = session(8);
        paint(&mut s);
        let id = convert(&mut s);
        s.execute(command, params).unwrap();
        let before = flat(&s);
        s.execute("edit.transform", json!({"layer": id, "matrix": [1, 0, 0, 1, 8, 6]})).unwrap();
        let after = flat(&s);
        // Inside the object (painted from (-6, 5) to (40, 38)) both before and after the move.
        for y in 8..30 {
            for x in 2..30 {
                let (a, b) = (before[(y * W + x) as usize], after[((y + 6) * W + x + 8) as usize]);
                assert!((0..4).all(|c| (a[c] - b[c]).abs() < 1e-3), "{command} at {x},{y}: {a:?} vs {b:?}");
            }
        }
    }
}

/// The native-source digest cache keys by allocation without keeping sources alive, never
/// returns a digest for different bytes, and stays within its capacity.
#[test]
fn native_digest_cache_is_bounded_weak_and_never_stale() {
    let mut cache = NativeDigests::new(4);
    let source = Arc::new(b"%PDF-1.7\nfirst".to_vec());
    let digest = *blake3::hash(&source).as_bytes();
    assert_eq!(cache.get(&source), None);
    cache.insert(&source, digest);
    assert_eq!(cache.get(&source), Some(digest));
    assert_eq!(Arc::strong_count(&source), 1, "the cache must not own the source");
    // Equal bytes in another allocation are a different identity: verified separately.
    let copy = Arc::new(source.as_ref().clone());
    assert_eq!(cache.get(&copy), None);
    // A dropped source's entry is pruned; a new source of the same length is never served
    // the old digest, even if the allocator reuses the buffer.
    drop(copy);
    let address = Arc::as_ptr(&source);
    drop(source);
    let replacement = Arc::new(b"%PDF-1.7\nother".to_vec());
    assert_ne!(Arc::as_ptr(&replacement), address, "the entry pins the old header address");
    assert_eq!(cache.get(&replacement), None);
    assert!(cache.entries.is_empty(), "dead entries are pruned");
    // Capacity is a hard bound with least-recently-used eviction.
    let live: Vec<Arc<Vec<u8>>> = (0..10u8).map(|n| Arc::new(vec![n; 8])).collect();
    for bytes in &live {
        cache.insert(bytes, *blake3::hash(bytes).as_bytes());
        assert!(cache.entries.len() <= 4);
    }
    assert!(live[..6].iter().all(|bytes| cache.get(bytes).is_none()));
    assert!(live[6..].iter().all(|bytes| cache.get(bytes) == Some(*blake3::hash(bytes).as_bytes())));
    assert!(live.iter().all(|bytes| Arc::strong_count(bytes) == 1));
    let mut disabled = NativeDigests::new(0);
    disabled.insert(&live[0], [0; 32]);
    assert!(disabled.entries.is_empty());
}

/// Commands edit sources copy-on-write. The cache keys by allocation, so it is only sound if a
/// remembered allocation can never be changed in place. A live `Weak` guarantees that:
/// `Arc::get_mut` refuses and `Arc::make_mut` moves the bytes to a new allocation (a miss), both
/// for a uniquely held source and for one shared with another document. Lookups also refresh
/// recency, so a source in active use is not evicted by newer one-off reads.
#[test]
fn native_digest_cache_misses_after_copy_on_write_and_keeps_recently_used_sources() {
    let mut cache = NativeDigests::new(2);
    let mut unique = Arc::new(b"%PDF-1.7\nunique".to_vec());
    let before = *blake3::hash(&unique).as_bytes();
    cache.insert(&unique, before);
    assert!(Arc::get_mut(&mut unique).is_none(), "a remembered allocation cannot be edited in place");
    let old_address = Arc::as_ptr(&unique);
    Arc::make_mut(&mut unique).extend_from_slice(b" edited");
    assert_ne!(Arc::as_ptr(&unique), old_address, "copy-on-write moved the edited bytes");
    assert_eq!(cache.get(&unique), None, "the edited source must be hashed again");
    // The entry for the old allocation is dead (its bytes are gone) and is pruned.
    assert!(cache.entries.is_empty());
    let mut shared = Arc::new(b"%PDF-1.7\nshared".to_vec());
    let other_document = Arc::clone(&shared);
    let digest = *blake3::hash(&shared).as_bytes();
    cache.insert(&shared, digest);
    Arc::make_mut(&mut shared).push(b'!');
    assert_eq!(cache.get(&shared), None);
    assert_eq!(cache.get(&other_document), Some(digest), "the untouched copy keeps its digest");
    assert_eq!(Arc::strong_count(&other_document), 1, "only the other document owns it");
    // Recency: `get` moves an entry to the back, so the next insert evicts the other one.
    let newer = Arc::new(vec![1u8; 4]);
    cache.insert(&newer, [1; 32]);
    assert_eq!(cache.get(&other_document), Some(digest));
    let newest = Arc::new(vec![2u8; 4]);
    cache.insert(&newest, [2; 32]);
    assert_eq!(cache.get(&other_document), Some(digest), "a recently read source survives eviction");
    assert_eq!(cache.get(&newer), None, "the least recently used entry was evicted");
    // A remembered source's buffer is released with its last owner: only a dead Weak remains.
    let weak = Arc::downgrade(&newest);
    drop(newest);
    assert!(weak.upgrade().is_none());
}

/// `replace` makes `params` the filter's whole settings, so a key the edit left out stops
/// applying; without it the params merge, as partial edits rely on. Either way it is one undo.
#[test]
fn set_params_replace_drops_the_keys_it_leaves_out() {
    let mut s = session(8);
    paint(&mut s);
    convert(&mut s);
    s.execute("image.adjustments.channelMixer", json!({"monochrome": true, "gray": [30, 30, 40, 0]})).unwrap();
    let params = |s: &Session| active_smart(s).smart_filters[0].params.clone();

    s.execute("layer.smartFilter.setParams", json!({"params": {"monochrome": false}})).unwrap();
    assert_eq!(params(&s), json!({"monochrome": false, "gray": [30, 30, 40, 0]}), "merged by default");

    let edit = json!({"monochrome": false, "red": [70, 30, 0, 0]});
    s.execute("layer.smartFilter.setParams", json!({"params": edit, "replace": true})).unwrap();
    assert_eq!(params(&s), edit, "replaced");

    s.undo();
    assert_eq!(params(&s), json!({"monochrome": false, "gray": [30, 30, 40, 0]}));
}

/// `replace` also holds for Shape Blur, whose settings otherwise merge before its shape resolves.
#[test]
fn set_params_replace_drops_a_shape_blur_radius_it_leaves_out() {
    let mut s = session(8);
    paint(&mut s);
    convert(&mut s);
    s.execute("filter.blur.shapeBlur", json!({"radius": 5, "shape": "circle"})).unwrap();
    let params = |s: &Session| active_smart(s).smart_filters[0].params.clone();

    s.execute("layer.smartFilter.setParams", json!({"params": {"shape": "circle"}})).unwrap();
    assert_eq!(params(&s)["radius"], json!(5), "merged by default");

    s.execute("layer.smartFilter.setParams", json!({"params": {"shape": "circle"}, "replace": true})).unwrap();
    assert!(params(&s).get("radius").is_none(), "replaced: {}", params(&s));
}

/// Mean absolute horizontal gradient of the first channel over `r`: high where the texture is sharp.
fn roughness(px: &[[f32; 4]], r: Rect) -> f32 {
    let n = ((r.x1 - r.x0 - 1) * (r.y1 - r.y0)) as f32;
    (r.y0..r.y1)
        .flat_map(|y| (r.x0..r.x1 - 1).map(move |x| (x, y)))
        .map(|(x, y)| (px[(y * W + x) as usize][0] - px[(y * W + x + 1) as usize][0]).abs())
        .sum::<f32>()
        / n
}

/// A Blur Gallery pin is a fraction of the smart object, so moving the object (which re-renders
/// the filter from the source) moves the blur with it instead of leaving it on the canvas. Two pins
/// of different strengths, so a pin that stayed on the canvas would show: the blurred and the sharp
/// region differ before the move, and both move with the object.
#[test]
fn blur_gallery_pins_move_with_the_smart_object() {
    let mut s = session(8);
    paint(&mut s);
    let id = convert(&mut s);
    s.execute("filter.blurGallery.fieldBlur", json!({"pins": [{"x": 0.25, "y": 0.25, "blur": 12.0}, {"x": 0.75, "y": 0.75, "blur": 0.0}]})).unwrap();
    let before = flat(&s);
    // The object spans (0,5)-(40,38): the strong pin sits near (10,13), the weak one near (30,29).
    let (strong, weak) = (Rect::new(6, 9, 15, 18), Rect::new(26, 25, 35, 34));
    assert!(roughness(&before, weak) > roughness(&before, strong) * 1.5, "the regions must differ before the move");
    s.execute("edit.transform", json!({"layer": id, "matrix": [1, 0, 0, 1, 8, 6], "interpolation": "nearest"})).unwrap();
    let after = flat(&s);
    for y in 18..30 {
        for x in 14..30 {
            let (a, b) = (before[(y * W + x) as usize], after[((y + 6) * W + x + 8) as usize]);
            assert!((0..4).all(|c| (a[c] - b[c]).abs() < 0.02), "at {x},{y}: {a:?} vs {b:?}");
        }
    }
    let moved = |r: Rect| Rect::new(r.x0 + 8, r.y0 + 6, r.x1 + 8, r.y1 + 6);
    assert!(roughness(&after, moved(weak)) > roughness(&after, moved(strong)) * 1.5, "and after it, at the object's new place");
}

/// A Blur Gallery filter records the space its pins are fractions of: the object for a new one (unless the caller said
/// otherwise), so a later reading doesn't depend on a default that could change.
#[test]
fn a_new_blur_gallery_filter_records_the_space_of_its_pins() {
    let mut s = session(8);
    paint(&mut s);
    convert(&mut s);
    s.execute("filter.blurGallery.fieldBlur", json!({"pins": [{"x": 0.5, "y": 0.5, "blur": 6.0}]})).unwrap();
    s.execute("filter.blurGallery.fieldBlur", json!({"pinSpace": "canvas", "pins": [{"x": 0.5, "y": 0.5, "blur": 6.0}]})).unwrap();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 2.0})).unwrap();
    let filters = &active_smart(&s).smart_filters;
    assert_eq!(filters[0].params[PIN_SPACE], json!(PIN_SPACE_OBJECT));
    assert_eq!(filters[1].params[PIN_SPACE], json!("canvas"), "a choice made is kept");
    assert!(filters[2].params.get(PIN_SPACE).is_none(), "other filters record none");
}

/// A Blur Gallery filter saved before pins followed the object (no `pinSpace`) keeps its canvas fractions: the object
/// sits in the lower half of the canvas, so the same tilt-shift sharpens the canvas centre when recorded without the
/// space and the object's centre when recorded with it.
#[test]
fn a_blur_gallery_filter_without_a_pin_space_keeps_canvas_fractions() {
    let mut s = session(8);
    let block = Rect::new(0, 24, W, H);
    s.edit("setup", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let mut data = Vec::new();
        for y in block.y0..block.y1 {
            for x in block.x0..block.x1 {
                let v = if (x + y) % 2 == 0 { 0.0 } else { 1.0 };
                data.extend(photocraft_raster::from_rgba(&fmt, [v, v, v, 1.0]));
            }
        }
        surf.write_region(block, &data);
        Ok(())
    })
    .unwrap();
    convert(&mut s);
    let tilt = json!({"centerX": 0.5, "centerY": 0.5, "blur": 10.0, "focus": 0.2, "transition": 0.3});
    s.execute("filter.blurGallery.tiltShift", tilt.clone()).unwrap();
    assert_eq!(active_smart(&s).smart_filters[0].params[PIN_SPACE], json!(PIN_SPACE_OBJECT));
    let sharp = |px: &[[f32; 4]], y: i32| (0..W - 1).map(|x| (px[(y * W + x) as usize][1] - px[(y * W + x + 1) as usize][1]).abs()).sum::<f32>();
    let object = flat(&s);
    // Rows 25 (the top of the object: the canvas centre is row 24), 36 (the object's centre) and 46 (its bottom).
    assert!(sharp(&object, 36) > sharp(&object, 25) * 2.0 && sharp(&object, 36) > sharp(&object, 46) * 2.0, "object fractions");
    // The same record without the space, as an earlier version saved it (the record never had one): canvas fractions.
    s.edit("an earlier record", |doc, active| {
        let layer = doc.layer_mut(active.unwrap()).unwrap();
        let LayerContent::Smart(sm) = &mut layer.content else { panic!("a smart object") };
        sm.smart_filters[0].params.as_object_mut().unwrap().remove(PIN_SPACE);
        Ok(())
    })
    .unwrap();
    // Editing another setting merges into the record, which keeps having no space.
    s.execute("layer.smartFilter.setParams", json!({"index": 0, "params": {"blur": 10.0}})).unwrap();
    assert!(active_smart(&s).smart_filters[0].params.get(PIN_SPACE).is_none());
    let legacy = flat(&s);
    assert!(sharp(&legacy, 25) > sharp(&legacy, 36) && sharp(&legacy, 25) > sharp(&legacy, 46) * 2.0, "canvas fractions: {}", sharp(&legacy, 25));
}

/// Replacing a Blur Gallery filter's params without naming a space keeps the space it was recorded in, as an editor
/// holding the settings may not know it; one that names a space sets it.
#[test]
fn replacing_a_blur_gallery_filters_params_keeps_its_pin_space() {
    let mut s = session(8);
    paint(&mut s);
    convert(&mut s);
    let pins = json!({"pins": [{"x": 0.5, "y": 0.5, "blur": 6.0}]});
    s.execute("filter.blurGallery.fieldBlur", pins.clone()).unwrap();
    s.execute("filter.blurGallery.fieldBlur", json!({"pinSpace": "canvas", "pins": [{"x": 0.5, "y": 0.5, "blur": 6.0}]})).unwrap();
    for index in 0..2 {
        s.execute("layer.smartFilter.setParams", json!({"index": index, "params": pins.clone(), "replace": true})).unwrap();
    }
    let filters = active_smart(&s).smart_filters;
    assert_eq!(filters[0].params[PIN_SPACE], json!(PIN_SPACE_OBJECT), "an object-space filter stays so");
    assert_eq!(filters[1].params[PIN_SPACE], json!("canvas"), "and a canvas-space one");
    s.execute(
        "layer.smartFilter.setParams",
        json!({"index": 0, "params": {"pinSpace": "canvas", "pins": [{"x": 0.5, "y": 0.5, "blur": 6.0}]}, "replace": true}),
    )
    .unwrap();
    assert_eq!(active_smart(&s).smart_filters[0].params[PIN_SPACE], json!("canvas"), "a space named is taken");
}

/// A filter applied to a Smart Object whose source can't be rendered works on the pixels it has, with the canvas (or
/// the selection) as its bounds: its pins are recorded as fractions of that, not of the object.
#[test]
fn a_blur_gallery_filter_on_an_unrenderable_source_records_the_canvas() {
    let mut s = session(8);
    paint(&mut s);
    let id = convert(&mut s);
    s.edit("source gone", |doc, _| {
        smart_mut(doc, LayerId(id))?.source = SmartSource::Linked { path: "/no/such/source.pcraft".into() };
        Ok(())
    })
    .unwrap();
    s.execute("filter.blurGallery.fieldBlur", json!({"pins": [{"x": 0.5, "y": 0.5, "blur": 6.0}]})).unwrap();
    assert_eq!(active_smart(&s).smart_filters[0].params[PIN_SPACE], json!("canvas"));
    // The first filter's white mask is made on the cached pixels too, so both commands are there; using them keeps the
    // pixels the filter gave, as a re-render has no source to read.
    assert!(active_smart(&s).filter_mask.is_some(), "the first filter brings a white mask");
    assert!(s.is_enabled("layer.smartFilter.deleteFilterMask") && s.is_enabled("layer.smartFilter.disableFilterMask"));
    let shown = flat(&s);
    s.execute("layer.smartFilter.disableFilterMask", json!({})).unwrap();
    assert!(!active_smart(&s).filter_mask.unwrap().enabled);
    assert_eq!(flat(&s), shown, "disabling a mask that hides nothing changes nothing");
    s.execute("layer.smartFilter.disableFilterMask", json!({})).unwrap();
    assert!(active_smart(&s).filter_mask.unwrap().enabled);
    s.execute("layer.smartFilter.deleteFilterMask", json!({})).unwrap();
    assert!(active_smart(&s).filter_mask.is_none());
    assert_eq!(flat(&s), shown, "deleting it changes nothing");
    assert_eq!(active_smart(&s).smart_filters.len(), 1);
}

/// On a source that can't be rendered a Blur Gallery filter's pins are fractions of the canvas whatever the selection
/// is: inside the selection the pixels equal those of the same filter applied with no selection.
#[test]
fn an_unrenderable_blur_gallery_filter_puts_its_pins_on_the_canvas_whatever_the_selection() {
    let pins = json!({"pins": [{"x": 0.25, "y": 0.25, "blur": 12.0}, {"x": 0.75, "y": 0.75, "blur": 0.0}]});
    let run = |selected: bool| {
        let mut s = session(8);
        paint(&mut s);
        let id = convert(&mut s);
        s.edit("source gone", |doc, _| {
            smart_mut(doc, LayerId(id))?.source = SmartSource::Linked { path: "/no/such/source.pcraft".into() };
            Ok(())
        })
        .unwrap();
        if selected {
            s.execute("select.rect", json!({"x": 6, "y": 8, "width": 20, "height": 20})).unwrap();
        }
        s.execute("filter.blurGallery.fieldBlur", pins.clone()).unwrap();
        flat(&s)
    };
    let (with, without) = (run(true), run(false));
    // The same document before any filter, to see that the blur did something inside the selection.
    let unfiltered = {
        let mut s = session(8);
        paint(&mut s);
        convert(&mut s);
        flat(&s)
    };
    let mut changed = 0;
    for y in 8..28 {
        for x in 6..26 {
            let i = (y * W + x) as usize;
            assert!((0..4).all(|c| (with[i][c] - without[i][c]).abs() < 0.02), "at {x},{y}: {:?} vs {:?}", with[i], without[i]);
            if (0..4).any(|c| (with[i][c] - unfiltered[i][c]).abs() > 0.02) {
                changed += 1;
            }
        }
    }
    assert!(changed > 0, "the filter changed pixels inside the selection");
}

/// A tilt-shift's centre is a fraction of the object: for an object in the lower part of a taller
/// canvas the sharp band sits at the object's vertical centre, not the canvas's.
#[test]
fn blur_gallery_pins_are_fractions_of_the_object() {
    let mut s = session(8);
    let block = Rect::new(0, 24, W, H);
    s.edit("setup", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let mut data = Vec::new();
        for y in block.y0..block.y1 {
            for x in block.x0..block.x1 {
                let v = if (x + y) % 2 == 0 { 0.0 } else { 1.0 };
                data.extend(photocraft_raster::from_rgba(&fmt, [v, v, v, 1.0]));
            }
        }
        surf.write_region(block, &data);
        Ok(())
    })
    .unwrap();
    convert(&mut s);
    s.execute("filter.blurGallery.tiltShift", json!({"centerX": 0.5, "centerY": 0.5, "blur": 10.0, "focus": 0.2, "transition": 0.3})).unwrap();
    let px = flat(&s);
    // Mean absolute horizontal gradient per row: high where the checkerboard is still sharp.
    let sharp = |y: i32| (0..W - 1).map(|x| (px[(y * W + x) as usize][1] - px[(y * W + x + 1) as usize][1]).abs()).sum::<f32>();
    let (centre, top, bottom) = (sharp(36), sharp(25), sharp(46));
    assert!(centre > top * 2.0 && centre > bottom * 2.0, "rows: top {top}, centre {centre}, bottom {bottom}");
}

/// A smart filter re-renders from its params alone, without the document's alpha channels (#7400): Lens Blur refuses an
/// alpha channel as its depth on a Smart Object, both when it is applied and when a recorded filter's params are edited
/// (merged or replaced), and the refused edit changes neither the filter nor the history.
#[test]
fn lens_blur_smart_filter_refuses_an_alpha_channel_depth_on_edit() {
    let mut s = session(8);
    paint(&mut s);
    s.execute("select.all", json!({})).unwrap();
    s.execute("select.saveSelection", json!({"name": "Depth"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("filter.convertForSmartFilters", json!({})).unwrap();
    let channel = json!({"radius": 4, "depthMap": "channel", "depthChannel": 0});
    let applied = s.execute("filter.blur.lensBlur", channel.clone()).unwrap_err().to_string();
    assert!(applied.contains("rasterize the layer first"), "{applied}");
    s.execute("filter.blur.lensBlur", json!({"radius": 4, "depthMap": "transparency"})).unwrap();
    let recorded = active_smart(&s).smart_filters[0].params.clone();
    let steps = s.active().unwrap().history.past_len();
    for replace in [false, true] {
        let e = s.execute("layer.smartFilter.setParams", json!({"index": 0, "params": channel, "replace": replace})).unwrap_err().to_string();
        assert!(e.contains("rasterize the layer first"), "replace={replace}: {e}");
        assert_eq!(active_smart(&s).smart_filters[0].params, recorded, "replace={replace}");
        assert_eq!(s.active().unwrap().history.past_len(), steps, "replace={replace}");
    }
    // Sources that need no channel stay editable.
    s.execute("layer.smartFilter.setParams", json!({"index": 0, "params": {"depthMap": "none"}})).unwrap();
    assert_eq!(active_smart(&s).smart_filters[0].params["depthMap"], json!("none"));
}

/// The box Free Transform and the Move tool's controls show on a smart object: the source rect's
/// corners where the placement puts them. Turned with the object; absent for a warped object and
/// for a pixel layer, whose box stays upright.
#[test]
fn placed_box_is_the_source_rect_through_the_placement() {
    let mut s = session(8);
    paint(&mut s);
    let pixels = s.active().unwrap();
    assert!(placed_box(&pixels.doc, pixels.doc.layer(pixels.active_layer.unwrap()).unwrap()).is_none(), "a pixel layer has no placed box");
    let id = convert(&mut s);
    s.execute("edit.transform", json!({"layer": id, "scaleX": 50, "scaleY": 50, "rotate": 30})).unwrap();
    let d = s.active().unwrap();
    let layer = d.doc.layer(LayerId(id)).unwrap();
    let (source, quad) = placed_box(&d.doc, layer).expect("a rotated smart object has a placed box");
    let h = placement(&active_smart(&s));
    let corners = [(source[0], source[1]), (source[2], source[1]), (source[2], source[3]), (source[0], source[3])];
    for (corner, got) in corners.iter().zip(quad) {
        let want = h.apply(corner.0, corner.1);
        assert!((want.0 - got[0]).abs() < 1e-9 && (want.1 - got[1]).abs() < 1e-9, "{corner:?} lands on {want:?}, not {got:?}");
    }
    assert!((quad[1][1] - quad[0][1]).abs() > 1e-3, "the top edge is turned with the object");
    s.execute("edit.transform.warp", json!({"style": "arc", "bend": 30})).unwrap();
    let d = s.active().unwrap();
    assert!(placed_box(&d.doc, d.doc.layer(LayerId(id)).unwrap()).is_none(), "a warped object keeps the warp's own box");
}

/// #18463 keeps a layer's blend mode on both the smart object and its contents. A contents layer
/// with a matching blend still folds, but not with a layer style: its shadow lands on
/// transparency inside the smart object and would blend with the layers beneath once folded.
#[test]
fn convert_to_layers_keeps_a_matching_blend_layer_with_effects_inside_a_group() {
    let mut s = session(8);
    s.edit("backdrop", |doc, _| {
        let bg = doc.layers[0].id;
        doc.layer_mut(bg).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, W, H), &[0.8, 0.8, 0.8, 1.0]);
        Ok(())
    })
    .unwrap();
    paint(&mut s);
    let id = s.active().unwrap().active_layer.unwrap();
    s.edit("style", |doc, _| {
        let l = doc.layer_mut(id).unwrap();
        l.blend = BlendMode::Overlay;
        l.effects.enabled = true;
        l.effects.items.push(crate::layer_style::effect_from_params("dropShadow", &json!({"distance": 6})).unwrap());
        Ok(())
    })
    .unwrap();
    convert(&mut s);
    let before = flat(&s);
    assert_eq!(convert_to_layers(&mut s)["group"], true, "the styled layer can't fold");
    assert!(max_diff(&flat(&s), &before) <= 1.0 / 255.0 + 1e-6, "the look is kept");
}
