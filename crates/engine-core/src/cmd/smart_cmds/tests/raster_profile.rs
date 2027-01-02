use super::*;
use craft_cms::Builtin;

fn png() -> Vec<u8> {
    let pixels = [128, 72, 184, 153].repeat(8 * 8);
    let image = photocraft_codecs::Image::from_u8(8, 8, photocraft_codecs::ChannelLayout::Rgba, pixels).unwrap();
    photocraft_codecs::encode(&image, photocraft_codecs::Format::Png, &Default::default()).unwrap()
}

#[test]
fn placed_png_keeps_converted_colours_on_transform_and_reopen() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("colour.png");
    std::fs::write(&path, png()).unwrap();
    for command in ["file.placeEmbedded", "file.placeLinked"] {
        for depth in [8, 16] {
            let mut s = session(depth);
            let place = json!({"path": path, "scale": 100});
            s.execute(command, place.clone()).unwrap();
            let pixel = |s: &Session| active_smart(s).cache.unwrap().rgba(32, 24);
            let original = pixel(&s);
            s.execute("edit.convertToProfile", json!({"profile": "linear-srgb", "intent": "relative", "dither": false})).unwrap();
            let converted = pixel(&s);
            assert!(converted[0] < original[0] - 0.2);
            assert_eq!(converted[3], original[3]);
            s.execute("edit.transform", json!({"matrix": [1, 0, 0, 1, 1, 0]})).unwrap();
            assert_eq!(pixel(&s), converted, "{command} at {depth} bits after transform");
            let state = s.active().unwrap();
            let id = state.active_layer.unwrap();
            let saved = photocraft_format::save_to_bytes(&state.doc, &Default::default()).unwrap();
            let mut reopened = photocraft_format::load_from_bytes(&saved).unwrap();
            assert!(refresh(&mut reopened, id).unwrap());
            assert_eq!(reopened.layer(id).unwrap().surface().unwrap().rgba(32, 24), converted);
            s.execute(command, place).unwrap();
            assert_eq!(pixel(&s), converted, "fresh placement");
        }
    }
}

#[test]
fn raster_profile_caches_follow_the_destination_and_embedded_source() {
    let mut src = decode_source("colour.png", &png()).unwrap();
    src.icc_profile = Some(Builtin::LinearSrgb.profile().to_bytes());
    let bytes = Arc::new(encode_source(&src).unwrap());
    let source = SmartSource::Embedded { file_name: "linear.pcraft".into(), bytes };
    let mut sm = SmartObject::new(source, Affine::IDENTITY, None);
    let mut srgb = src.clone();
    srgb.icc_profile = Some(Builtin::Srgb.profile().to_bytes());
    for mode in [None, Some(photocraft_doc::StackMode::Mean)] {
        sm.stack_mode = mode;
        let original = render(&src, &sm).unwrap().unwrap();
        let converted = render(&srgb, &sm).unwrap().unwrap();
        assert!(converted.rgba(2, 2)[0] > original.rgba(2, 2)[0] + 0.15, "source colours must change in sRGB, stack {mode:?}");
        assert_eq!(render(&src, &sm).unwrap().unwrap(), original);
        let mut filtered = sm.clone();
        filtered.smart_filters.push(SmartFilter {
            command: "image.adjustments.invert".into(),
            params: json!({}),
            blend: BlendMode::Normal,
            opacity: 1.0,
            visible: true,
        });
        for (doc, pixels) in [(&src, &original), (&srgb, &converted)] {
            let expected = apply_smart_filters(pixels, &filtered, doc.bounds()).unwrap();
            assert_eq!(render(doc, &filtered).unwrap().unwrap(), expected);
        }
    }
}

#[test]
fn converted_layer_tracks_profile_across_depth_changes() {
    let mut s = session(8);
    s.execute("edit.assignProfile", json!({"profile": "adobe-rgb-compat"})).unwrap();
    paint(&mut s);
    convert(&mut s);
    for command in ["image.mode.bits32", "image.mode.bits8"] {
        s.execute(command, json!({})).unwrap();
        let expected = active_smart(&s).cache.unwrap().rgba(8, 10);
        s.execute("edit.transform", json!({"matrix": [1, 0, 0, 1, 1, 0]})).unwrap();
        let moved = active_smart(&s).cache.unwrap().rgba(9, 10);
        assert!(max_diff(&[expected], &[moved]) < 1.1 / 255.0, "{command}: {expected:?} vs {moved:?}");
    }
}

#[test]
fn placing_into_another_profile_matches_converting_the_source() {
    for (mode, depth, profile) in [("rgb", 32, "linear-srgb"), ("gray", 16, "sgray"), ("cmyk", 8, "coated-cmyk"), ("lab", 8, "lab")] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8, "depth": depth, "mode": mode, "profile": profile})).unwrap();
        let dst = crate::color_cmds::document_profile(&s.active().unwrap().doc);
        let mut control = decode_source("control.png", &png()).unwrap();
        let fmt = s.active().unwrap().doc.pixel_format();
        crate::image_cmds::convert_layers_depth(&mut control.layers, &crate::video_cmds::Tones::default(), fmt.sample);
        control.depth = fmt.sample;
        crate::color_cmds::convert_document(&mut control, &dst, craft_cms::Intent::RelativeColorimetric, true).unwrap();
        let expected = control.layers[0].surface().unwrap().pixel(2, 2);
        crate::file_cmds::place_bytes(&mut s, "colour.png", png(), None, &json!({"smartObject": true, "scale": 100})).unwrap();
        let sm = active_smart(&s);
        let refreshed = render(&s.active().unwrap().doc, &sm).unwrap().unwrap();
        assert_eq!(sm.cache.unwrap().pixel(2, 2), expected, "fresh {mode}");
        assert_eq!(refreshed.pixel(2, 2), expected, "refreshed {mode}");
    }
}

#[test]
fn untagged_float_source_keeps_hdr_and_converts_before_narrowing() {
    let mut src = Document::new("float", Size::new(2, 2), ColorMode::Rgb, SampleType::F32);
    let mut pixels = Surface::new(src.pixel_format());
    // The first channel rounds to zero in linear U8 but is visible when encoded in sRGB.
    pixels.fill_rect(src.bounds(), &[0.001, 0.25, 1.5, 0.5]);
    src.layers.push(Layer::new("float", LayerContent::Raster(pixels)));
    let source = SmartSource::Embedded { file_name: "float.pcraft".into(), bytes: Arc::new(encode_source(&src).unwrap()) };
    let sm = SmartObject::new(source, Affine::IDENTITY, None);
    let hdr = render(&src, &sm).unwrap().unwrap().rgba(0, 0);
    assert!(hdr[2] > 1.0, "matching profiles keep HDR samples");
    let mut dst = Document::new("integer", src.size, ColorMode::Rgb, SampleType::U8);
    for tag in [None, Some(Arc::new(vec![1, 2, 3])), Some(Builtin::SGray.profile().to_bytes())] {
        dst.icc_profile = tag;
        let encoded = render(&dst, &sm).unwrap().unwrap().rgba(0, 0);
        assert!(encoded[0] > 0.0 && encoded[1] > hdr[1], "expected the RGB fallback, got {encoded:?}");
        assert!((encoded[3] - hdr[3]).abs() < 1.0 / 255.0);
    }
}

#[test]
fn converted_inks_and_lab_survive_source_eviction_and_translation() {
    for mode in ["cmyk", "lab"] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": W, "height": H, "mode": mode, "depth": 8, "background": "transparent"})).unwrap();
        paint(&mut s);
        convert(&mut s);
        let sm = active_smart(&s);
        let SmartSource::Embedded { bytes, .. } = sm.source else { panic!("expected an embedded source") };
        let cache = sm.cache.unwrap();
        let original = cache.read_region(Rect::new(0, 5, 40, 38));
        super::super::source::evict_source(&bytes, cache.format());
        s.execute("edit.transform", json!({"matrix": [1, 0, 0, 1, 1, 0]})).unwrap();
        let moved = active_smart(&s).cache.unwrap().read_region(Rect::new(1, 5, 41, 38));
        assert!(moved == original, "{mode}: a cold translation changed the stored channels");
    }
}

#[test]
fn mean_stack_uses_tagged_cmyk_frames_in_srgb() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width":8, "height":8,"mode":"cmyk","depth":8,"background":"transparent"})).unwrap();
    s.execute("edit.assignProfile", json!({"profile":"coated-fogra39"})).unwrap();
    s.edit("Paint inks", |doc, _| {
        let bounds = doc.bounds();
        doc.layers[0].surface_mut().unwrap().fill_rect(bounds, &[1.0, 0.6, 0.1, 0.35, 1.0]);
        Ok(())
    })
    .unwrap();
    let src = &s.active().unwrap().doc;
    let expected = photocraft_compose::render_layer_in(src, &src.layers[0], src.bounds()).px[0];
    let source = SmartSource::Embedded { file_name: "inks.pcraft".into(), bytes: Arc::new(encode_source(src).unwrap()) };
    let mut sm = SmartObject::new(source, Affine::IDENTITY, None);
    sm.stack_mode = Some(photocraft_doc::StackMode::Mean);
    let dst = decode_source("colour.png", &png()).unwrap();
    let actual = render(&dst, &sm).unwrap().unwrap().rgba(2, 2);
    assert!(max_diff(&[expected], &[actual]) <= 1.1 / 255.0, "expected {expected:?}, got {actual:?}");
}
