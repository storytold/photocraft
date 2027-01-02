use super::*;
use craft_cms::Builtin;

const SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><rect width="8" height="8" fill="#808080"/></svg>"##;

#[test]
fn svg_builtin_srgb_keeps_direct_render_at_each_depth() {
    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><rect width="4" height="8" fill="#336699"/><rect x="4" width="4" height="4" fill="#e65c1a" fill-opacity="0.5"/></svg>"##;
    for depth in DEPTHS {
        let s = session(depth);
        let mut doc = (*s.active().unwrap().doc).clone();
        for explicit_profile in [false, true] {
            doc.icc_profile = explicit_profile.then(|| Builtin::Srgb.profile().to_bytes());
            let expected = svg_source_image(svg, doc.pixel_format(), 1.0).unwrap();
            let actual = svg_source_image_in(svg, &doc, 1.0).unwrap();
            assert_eq!(actual.bounds, expected.bounds);
            assert_eq!(actual.surface, expected.surface, "sRGB at {depth}-bit, explicit={explicit_profile}");
        }
    }
}

#[test]
fn svg_smart_rerender_checks_embedded_raster_dimensions() {
    let mut header = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    header.extend_from_slice(&32768u32.to_be_bytes());
    header.extend_from_slice(&32768u32.to_be_bytes());
    header.extend_from_slice(&[8, 6, 0, 0, 0]);
    let data = header.iter().map(|byte| format!("%{byte:02X}")).collect::<String>();
    let svg =
        format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1\" height=\"1\"><image width=\"1\" height=\"1\" href=\"data:image/png,{data}\"/></svg>");
    assert!(svg_source_image(svg.as_bytes(), PixelFormat::RGBA32F, 1.0).unwrap_err().to_string().contains("decoded pixel budget"));
    let s = session(8);
    let smart = SmartObject::new(SmartSource::Embedded { file_name: "Clipboard.svg".into(), bytes: Arc::new(svg.into_bytes()) }, Affine::IDENTITY, None);
    assert!(render(&s.active().unwrap().doc, &smart).unwrap_err().to_string().contains("decoded pixel budget"));
}

/// An SVG with many shapes opens as editable layers for its contents and Stack Mode, as
/// File › Open does, under the SVG import's own retained-pixel budget.
#[test]
fn svg_smart_contents_and_stack_open_many_shapes_as_layers() {
    // A quarter of the frames are white and the rest black, so the mean (a quarter grey) differs
    // from the first frame, the median, the minimum and the maximum.
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"256\" height=\"256\">{}{}</svg>",
        "<rect width=\"256\" height=\"256\" fill=\"#fff\"/>".repeat(100),
        "<rect width=\"256\" height=\"256\"/>".repeat(300)
    );
    assert_eq!(decode_source("Clipboard.svg", svg.as_bytes()).unwrap().layers.len(), 400);
    let stacked = stack_image("Clipboard.svg", svg.as_bytes(), PixelFormat::RGBA32F, photocraft_doc::StackMode::Mean).unwrap();
    let square = Rect::from_xywh(0, 0, 256, 256);
    assert_eq!(stacked.bounds, square);
    assert_eq!(stacked.surface.content_bounds(), square);
    let px = stacked.surface.pixel(128, 128);
    assert_eq!(px[3], 1.0, "every frame is opaque");
    // The mean is a quarter grey in the SVG's 8-bit sRGB (64 of 255), which the 32-bit surface
    // holds as linear light.
    let quarter = ((64.0 / 255.0 + 0.055) / 1.055f32).powf(2.4);
    for &c in &px[..3] {
        assert!((c - quarter).abs() < 1e-4, "the mean of 100 white and 300 black frames is {quarter}, got {c}");
    }
}

/// Stack Mode renders a float frame per layer: an SVG whose shapes would need more than 1 GiB of
/// them (40 full-HD shapes, 1.3 GB) is refused before any is rendered, while its contents open.
#[test]
fn svg_stack_mode_refuses_frames_past_its_budget() {
    let svg = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1920\" height=\"1080\">{}</svg>", "<rect width=\"10\" height=\"10\"/>".repeat(40));
    assert_eq!(decode_source("Many.svg", svg.as_bytes()).unwrap().layers.len(), 40);
    let error = stack_image("Many.svg", svg.as_bytes(), PixelFormat::RGBA32F, photocraft_doc::StackMode::Mean).unwrap_err();
    assert!(error.to_string().contains("Stack Mode"), "{error}");
}

/// An ordinary layout (a 1920 × 1080 SVG with 12 shapes) placed as a smart object: Replace
/// Contents with another like it and Convert to Layers both work through their commands.
#[test]
fn ordinary_layered_svg_contents_replace_and_convert_to_layers() {
    let rects: String = (0..12).map(|i| format!("<rect x=\"{}\" width=\"100\" height=\"100\" fill=\"#336699\"/>", i * 150)).collect();
    let svg = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1920\" height=\"1080\">{rects}</svg>");
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 1920, "height": 1080})).unwrap();
    crate::file_cmds::place_bytes(&mut s, "Layout.svg", svg.clone().into_bytes(), None, &json!({"smartObject": true})).unwrap();
    let dir = std::env::temp_dir().join(format!("pcraft-svg-layout-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Layout 2.svg");
    std::fs::write(&path, svg.replace("#336699", "#993366")).unwrap();
    s.execute("layer.smartObjects.replaceContents", json!({"path": path.to_str().unwrap()})).unwrap();
    std::fs::remove_dir_all(&dir).ok();
    let r = s.execute("layer.smartObjects.convertToLayers", json!({})).unwrap();
    let doc = &s.active().unwrap().doc;
    let group = doc.layer(LayerId(r["layer"].as_u64().unwrap())).unwrap();
    assert_eq!(group.children().map(<[Layer]>::len), Some(12), "the 12 shapes become 12 layers");
}

/// Convert to Layers on an SVG scaled to fill a 4K document: four full-canvas shapes (33 MP of
/// shape caches, as many as four full-canvas layers anywhere) unpack.
#[test]
fn convert_to_layers_unpacks_full_canvas_shapes_in_a_4k_document() {
    let svg = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"384\" height=\"216\">{}</svg>", "<rect width=\"384\" height=\"216\"/>".repeat(4));
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 3840, "height": 2160})).unwrap();
    let placed = crate::file_cmds::place_bytes(&mut s, "Full.svg", svg.into_bytes(), None, &json!({"smartObject": true})).unwrap();
    let id = LayerId(placed["layer"].as_u64().unwrap());
    let LayerContent::Smart(sm) = &mut Arc::make_mut(s.active_mut().unwrap().doc_mut()).layer_mut(id).unwrap().content else { panic!("smart") };
    sm.transform = Affine { m: [10.0, 0.0, 0.0, 10.0, 0.0, 0.0] };
    let r = s.execute("layer.smartObjects.convertToLayers", json!({"layer": id.0})).unwrap();
    let doc = &s.active().unwrap().doc;
    let shapes = doc.layer(LayerId(r["layer"].as_u64().unwrap())).unwrap().children().expect("Convert to Layers makes a group");
    assert_eq!(shapes.len(), 4, "the four shapes become four layers");
    for (i, shape) in shapes.iter().enumerate() {
        assert_eq!(shape.surface().map(Surface::content_bounds), Some(doc.bounds()), "shape {i} is scaled to fill the 4K canvas");
    }
}

/// An SVG with an embedded image the bounded resolver can't read (an unknown MIME type) places
/// and renders the rest of the drawing, as it did before the bounded render.
#[test]
fn svg_with_an_unreadable_embedded_image_still_places() {
    for href in ["data:image/x-foo,abc", "data:image/png;base64,A"] {
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"8\" height=\"8\"><image width=\"4\" height=\"4\" href=\"{href}\"/><rect x=\"4\" width=\"4\" height=\"8\" fill=\"#ff0000\"/></svg>"
        );
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        let placed = crate::file_cmds::place_bytes(&mut s, "Logo.svg", svg.as_bytes().to_vec(), None, &json!({"smartObject": true})).unwrap();
        let warnings = placed["warnings"].as_array().unwrap();
        assert_eq!(warnings.len(), 1, "{href}: {warnings:?}");
        assert!(warnings[0].as_str().unwrap().contains("embedded image was omitted"));
        let doc = &s.active().unwrap().doc;
        let LayerContent::Smart(sm) = &doc.layer(LayerId(placed["layer"].as_u64().unwrap())).unwrap().content else { panic!("smart") };
        assert_eq!(sm.cache.as_ref().unwrap().rgba(6, 4), [1.0, 0.0, 0.0, 1.0]);
        assert!(matches!(&sm.source, SmartSource::Embedded { file_name, bytes } if file_name == "Logo.svg" && bytes.as_slice() == svg.as_bytes()));
        // The warning render must neither repair the original bytes nor populate strict caches.
        assert!(render(doc, sm).is_err(), "{href}");
    }
}

/// Warp setup measures the source frame with a bounded parse and no canvas-area limit.
/// Stack Mode and Edit Contents build the SVG's layers.
#[test]
fn svg_warp_frame_uses_bounded_bounds() {
    // 256 × 256 × 400 shapes = 26,214,400 pixels of layer caches, over the 24 MP budget.
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"256\" height=\"256\">{}</svg>",
        "<rect width=\"256\" height=\"256\" fill=\"#336699\"/>".repeat(400)
    );
    let s = session(8);
    let doc = s.active().unwrap().doc.clone();
    let mut smart =
        SmartObject::new(SmartSource::Embedded { file_name: "Clipboard.svg".into(), bytes: Arc::new(svg.clone().into_bytes()) }, Affine::IDENTITY, None);
    let bounds = [0.0, 0.0, 256.0, 256.0];
    assert_eq!(source_box(&doc, &smart), Some(bounds));
    smart.warp = Some(photocraft_geom::warp::Warp::custom(photocraft_geom::warp::BezierMesh::identity(bounds, 1, 1), bounds));
    assert_eq!(source_box(&doc, &smart), Some(bounds), "a warped SVG keeps its frame");
    let warped = render(&doc, &smart).unwrap().unwrap();
    assert!((warped.pixel(10, 10)[2] - 0x99 as f32 / 255.0).abs() < 0.01, "the bounded warp render draws the SVG");
    assert_eq!(decode_source("Clipboard.svg", svg.as_bytes()).unwrap().layers.len(), 400);
    smart.warp = None;
    smart.stack_mode = Some(photocraft_doc::StackMode::Mean);
    assert_eq!(source_box(&doc, &smart), Some(bounds), "Stack Mode gets the layered import's frame");
    // `bounded_canvas_bounds` keeps the exact 24 MP canvas-area limit. `source_box` measures
    // the frame without rendering the drawing, including canvases over 24 MP (#29941).
    let canvas = |h: u32| format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"4000\" height=\"{h}\"><rect width=\"8\" height=\"8\"/></svg>");
    let frame = |svg: &str| {
        source_box(
            &doc,
            &SmartObject::new(SmartSource::Embedded { file_name: "Big.svg".into(), bytes: Arc::new(svg.as_bytes().to_vec()) }, Affine::IDENTITY, None),
        )
    };
    let at_limit = canvas(6000);
    let over_limit = canvas(6001);
    assert_eq!(photocraft_io::svg::bounded_canvas_bounds(at_limit.as_bytes(), 24_000_000).unwrap(), Rect::new(0, 0, 4000, 6000));
    assert!(photocraft_io::svg::bounded_canvas_bounds(over_limit.as_bytes(), 24_000_000).is_err());
    assert_eq!(frame(&at_limit), Some([0.0, 0.0, 4000.0, 6000.0]));
    assert_eq!(frame(&over_limit), Some([0.0, 0.0, 4000.0, 6001.0]));
}

#[test]
fn svg_smart_render_cache_tracks_destination_profile_and_transform() {
    for depth in DEPTHS {
        let s = session(depth);
        let srgb = (*s.active().unwrap().doc).clone();
        let mut linear = srgb.clone();
        linear.icc_profile = Some(Builtin::LinearSrgb.profile().to_bytes());
        let mut smart = SmartObject::new(SmartSource::Embedded { file_name: "clipboard.svg".into(), bytes: Arc::new(SVG.to_vec()) }, Affine::IDENTITY, None);
        let original = render(&srgb, &smart).unwrap().unwrap();
        let (reported, warnings) = render_with_warnings(&srgb, &smart).unwrap();
        assert!(warnings.is_empty());
        assert_eq!(reported.unwrap(), original, "warning-bearing sRGB parity");
        let corrected = render(&linear, &smart).unwrap().unwrap();
        let (reported, warnings) = render_with_warnings(&linear, &smart).unwrap();
        assert!(warnings.is_empty());
        assert_eq!(reported.unwrap(), corrected, "warning-bearing ICC parity");
        assert!((original.pixel(3, 3)[0] - 128.0 / 255.0).abs() < 0.01);
        assert!((corrected.pixel(3, 3)[0] - 0.216).abs() < 0.01, "linear profile at {depth}-bit");
        assert_eq!(render(&srgb, &smart).unwrap().unwrap(), original, "profile-specific placed cache");
        smart.transform = Affine { m: [2.0, 0.0, 0.0, 2.0, 4.0, 2.0] };
        let scaled = render(&linear, &smart).unwrap().unwrap();
        assert!((scaled.pixel(10, 8)[0] - corrected.pixel(3, 3)[0]).abs() < 0.01, "scale must keep corrected colours");
        assert_eq!(scaled.format(), linear.pixel_format());
        let bounds = [0.0, 0.0, 8.0, 8.0];
        smart.warp = Some(photocraft_geom::warp::Warp::custom(photocraft_geom::warp::BezierMesh::identity(bounds, 1, 1), bounds));
        let warped = render(&linear, &smart).unwrap().unwrap();
        let (reported, warnings) = render_with_warnings(&linear, &smart).unwrap();
        assert!(warnings.is_empty());
        assert_eq!(reported.unwrap(), warped, "warning-bearing warp parity");
        assert!((warped.pixel(10, 8)[0] - corrected.pixel(3, 3)[0]).abs() < 0.01, "warp must keep corrected colours");
        linear.layers = vec![Layer::new("Saved SVG", LayerContent::Smart(smart.clone()))].into();
        let saved = encode_source(&linear).unwrap();
        let reopened = decode_source("saved.pcraft", &saved).unwrap();
        let LayerContent::Smart(restored) = &reopened.layers[0].content else { panic!("smart object lost on save") };
        assert_eq!(restored.source, smart.source);
        assert_eq!(restored.transform, smart.transform);
        let rerendered = render(&reopened, restored).unwrap().unwrap();
        assert!((rerendered.pixel(10, 8)[0] - corrected.pixel(3, 3)[0]).abs() < 0.01, "saved source keeps ICC and warp");
    }
}

#[test]
fn warning_bearing_svg_render_keeps_visible_filters_without_poisoning_strict_cache() {
    let clean = br##"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><rect x="4" width="4" height="8" fill="#ff0000"/></svg>"##;
    let omitted = br##"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><image width="4" height="4" href="data:image/bmp,BM"/><rect x="4" width="4" height="8" fill="#ff0000"/></svg>"##;
    let s = session(8);
    let doc = &s.active().unwrap().doc;
    let mut smart = SmartObject::new(SmartSource::Embedded { file_name: "Artwork.svg".into(), bytes: Arc::new(clean.to_vec()) }, Affine::IDENTITY, None);
    let unfiltered = render(doc, &smart).unwrap().unwrap();
    smart.smart_filters.push(SmartFilter {
        command: "filter.blur.gaussianBlur".into(),
        params: json!({"radius": 2}),
        blend: BlendMode::Normal,
        opacity: 1.0,
        visible: true,
    });
    let expected = render(doc, &smart).unwrap().unwrap();
    assert_ne!(expected, unfiltered, "the visible filter must actually change pixels");
    smart.source = SmartSource::Embedded { file_name: "Artwork.svg".into(), bytes: Arc::new(omitted.to_vec()) };
    let (actual, warnings) = render_with_warnings(doc, &smart).unwrap();
    assert_eq!(actual.unwrap(), expected);
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("embedded image was omitted"));
    assert!(render(doc, &smart).is_err(), "warning-bearing filter results must not enter strict caches");
}

/// Warningless layered decoding must not cache the partial pixels that warning-bearing File
/// Open is allowed to expose. Repeated calls exercise both source and Stack Mode cache paths.
#[test]
fn svg_stack_and_source_caches_refuse_omitted_images() {
    for href in ["data:image/x-foo,abc", "data:image/png;base64,not-base64", "data:image/png;base64"] {
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><image width="4" height="4" href="{href}"/><rect x="4" width="4" height="8" fill="#ff0000"/></svg>"##
        );
        let imported = photocraft_io::svg::import_svg_bounded_images("Omitted.svg", svg.as_bytes(), 24_000_000).unwrap();
        assert!(imported.warnings.iter().any(|w| w.contains("embedded image was omitted")));
        for _ in 0..2 {
            assert!(decode_source("Omitted.svg", svg.as_bytes()).is_err());
            assert!(source_image("Omitted.svg", svg.as_bytes(), PixelFormat::RGBA32F).is_err());
            assert!(stack_image("Omitted.svg", svg.as_bytes(), PixelFormat::RGBA32F, photocraft_doc::StackMode::Mean).is_err());
        }
        let s = session(8);
        let mut smart = SmartObject::new(SmartSource::Embedded { file_name: "Omitted.svg".into(), bytes: Arc::new(svg.into_bytes()) }, Affine::IDENTITY, None);
        smart.stack_mode = Some(photocraft_doc::StackMode::Mean);
        assert!(render(&s.active().unwrap().doc, &smart).is_err());
        assert!(render_with_warnings(&s.active().unwrap().doc, &smart).is_err(), "Stack Mode must not suppress layered import omissions");
    }
    assert!(stack_image("Complete.svg", SVG, PixelFormat::RGBA32F, photocraft_doc::StackMode::Mean).is_ok());
}

/// The commands that turn SVG contents into layers say which shapes came out as pixels.
#[test]
fn commands_that_open_svg_contents_say_what_is_no_longer_editable() {
    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><defs><linearGradient id="g" x2="0.25" spreadMethod="reflect"><stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient></defs><rect width="64" height="64" fill="url(#g)"/></svg>"##;
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    crate::file_cmds::place_bytes(&mut s, "Bands.svg", svg.to_vec(), None, &json!({"smartObject": true})).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let export = json!({"path": dir.path().join("Bands.pcraft").to_str().unwrap()});
    // Edit Contents last: it makes the contents the active document.
    for (id, params) in [("exportContents", export), ("convertToLayers", json!({})), ("editContents", json!({}))] {
        if id == "editContents" {
            s.execute("edit.undo", json!({})).unwrap();
        }
        let reply = s.execute(&format!("layer.smartObjects.{id}"), params).unwrap();
        let told = reply["warnings"].as_array().is_some_and(|w| w.iter().any(|w| w.as_str().is_some_and(|w| w.contains("not editable"))));
        assert!(told, "{id}: {reply}");
    }
}

/// #29941: a placed SVG whose canvas exceeds 24 MP (5120 × 5120) and whose PSD `SoLd` record
/// stores another size (2560 × 2560 at 12.5 %, covering 320 × 320) still gets `source_box` and
/// `placed_box`, and redraws (move, filter, scale) keep the 320 × 320 frame rather than doubling
/// to 640 × 640.
#[test]
fn huge_svg_psd_placed_layer_keeps_its_frame_and_box() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="5120" height="5120"><rect width="5120" height="5120" fill="#cc3333"/></svg>"##;
    assert!(photocraft_io::svg::bounded_canvas_bounds(svg.as_bytes(), 24_000_000).is_err(), "canvas is over 24 MP");

    let sold_transform = Affine { m: [0.125, 0.0, 0.0, 0.125, 40.0, 24.0] };
    let spec = photocraft_io::smart_map::PlacedSpec {
        idnt: "huge-svg-uuid",
        placed: "huge-svg-placed",
        transform: sold_transform,
        perspective: None,
        size: (2560.0, 2560.0),
        dpi: 72.0,
        warp: None,
        filter_fx: None,
    };
    let mut warnings = Vec::new();
    let sold = photocraft_io::smart_map::sold_bytes(None, &spec, &mut warnings);
    let parsed = photocraft_io::smart_map::parse_sold(&sold).expect("valid SoLd");

    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 800})).unwrap();
    let mut cache = Surface::new(s.active().unwrap().doc.pixel_format());
    cache.fill_rect(Rect::new(40, 24, 360, 344), &[0.8, 0.2, 0.2, 1.0]);
    let mut sm =
        SmartObject::new(SmartSource::Embedded { file_name: "Poster.svg".into(), bytes: Arc::new(svg.as_bytes().to_vec()) }, parsed.transform, Some(cache));
    sm.psd_raw = Some(Arc::new(sold));
    let layer = Layer::new("Poster", LayerContent::Smart(sm));
    let id = layer.id;
    s.edit("psd huge svg", |doc, active| {
        doc.layers.push(layer);
        *active = Some(id);
        Ok(())
    })
    .unwrap();

    let near_quad = |got: [[f64; 2]; 4], want: [[f64; 2]; 4]| got.iter().flatten().zip(want.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-6);
    let near_rect = |got: Rect, want: Rect| {
        (got.x0 - want.x0).abs() <= 2 && (got.y0 - want.y0).abs() <= 2 && (got.x1 - want.x1).abs() <= 2 && (got.y1 - want.y1).abs() <= 2
    };

    {
        let doc = &s.active().unwrap().doc;
        let l = doc.layer(id).unwrap();
        let LayerContent::Smart(sm) = &l.content else { panic!("smart") };
        assert_eq!(source_box(doc, sm), Some([0.0, 0.0, 5120.0, 5120.0]));
        let (src, quad) = placed_box(doc, l).expect("Free Transform gets a box");
        assert_eq!(src, [0.0, 0.0, 5120.0, 5120.0]);
        assert!(near_quad(quad, [[40.0, 24.0], [360.0, 24.0], [360.0, 344.0], [40.0, 344.0]]), "initial box: {quad:?}");
    }

    // Move: redraws from the SVG and must keep 320 × 320 (not 640 × 640).
    s.execute("edit.transform", json!({"dx": 16, "dy": 8})).unwrap();
    {
        let doc = &s.active().unwrap().doc;
        let l = doc.layer(id).unwrap();
        let LayerContent::Smart(sm) = &l.content else { panic!("smart") };
        let drawn = sm.cache.as_ref().expect("rendered cache").content_bounds();
        assert!(near_rect(drawn, Rect::new(56, 32, 376, 352)), "moved frame should be 320 × 320, got {drawn:?}");
        let (_, quad) = placed_box(doc, l).expect("moved box");
        assert!(near_quad(quad, [[56.0, 32.0], [376.0, 32.0], [376.0, 352.0], [56.0, 352.0]]), "moved box: {quad:?}");
    }

    // Smart filter toggle/apply: keeps the 320 × 320 frame.
    s.execute("image.adjustments.invert", json!({})).unwrap();
    {
        let doc = &s.active().unwrap().doc;
        let LayerContent::Smart(sm) = &doc.layer(id).unwrap().content else { panic!("smart") };
        let drawn = sm.cache.as_ref().expect("filtered cache").content_bounds();
        assert!(near_rect(drawn, Rect::new(56, 32, 376, 352)), "filtered frame should stay 320 × 320, got {drawn:?}");
    }

    // Scale to 50 %: becomes 160 × 160, not 320 × 320.
    s.execute("edit.transform", json!({"scaleX": 50, "scaleY": 50})).unwrap();
    {
        let doc = &s.active().unwrap().doc;
        let LayerContent::Smart(sm) = &doc.layer(id).unwrap().content else { panic!("smart") };
        let drawn = sm.cache.as_ref().expect("scaled cache").content_bounds();
        assert!((drawn.width() as i32 - 160).abs() <= 2 && (drawn.height() as i32 - 160).abs() <= 2, "scaled frame should be 160 × 160, got {drawn:?}");
    }
}
