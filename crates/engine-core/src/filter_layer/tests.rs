//! Filter layers (#11408) through the real entry points: the commands, and the compositor with the
//! engine's filters installed.

use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_compose::{Buffer, PREFIX_CACHE_BYTES, PrefixCache, render, render_cached, render_tiled};
use photocraft_doc::{Document, FilterLayer, Layer, LayerContent, LayerId, Rect, Size};
use serde_json::json;

use super::install_renderer;
use crate::Session;

const W: i32 = 64;
const H: i32 = 40;

/// A pixel layer, opaque black over `rect` and transparent elsewhere.
fn black(d: &Document, name: &str, rect: Rect) -> Layer {
    let mut l = Layer::raster(name, d.pixel_format());
    if let Some(s) = l.surface_mut() {
        s.fill_rect(rect, &photocraft_raster::from_rgba(&d.pixel_format(), [0.0, 0.0, 0.0, 1.0]));
    }
    l
}

fn blur(radius: f64) -> Layer {
    Layer::new("Blur", LayerContent::Filter(FilterLayer { command: "filter.blur.gaussianBlur".into(), params: json!({ "radius": radius }) }))
}

/// A `width` × [`H`] document on white with `layers` above the Background.
fn doc(depth: SampleType, width: i32, layers: impl FnOnce(&Document) -> Vec<Layer>) -> Document {
    let mut d = Document::with_background("filter layers", Size::new(width as u32, H as u32), ColorMode::Rgb, depth, Color::WHITE);
    for l in layers(&d) {
        d.layers.push(l);
    }
    d
}

fn composite(d: &Document) -> Buffer {
    render(d, d.bounds())
}

/// The red channel at (`x`, `y`): black 0, white 1.
fn red(b: &Buffer, x: i32, y: i32) -> f32 {
    b.get(x, y)[0]
}

/// The largest difference of any sample of two renders of the same rect.
fn max_diff(a: &Buffer, b: &Buffer) -> f32 {
    assert_eq!(a.rect, b.rect);
    a.px.iter().zip(&b.px).flat_map(|(p, q)| (0..4).map(move |c| (p[c] - q[c]).abs())).fold(0.0, f32::max)
}

/// A session with a 64 × 40 white document and a layer "Edge", black left of x = 32.
fn edge_session() -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": W, "height": H})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Edge"})).unwrap();
    let edge = s.active().unwrap().active_layer.unwrap();
    // Fill is registered above this crate; the pixels go in directly.
    let doc = std::sync::Arc::make_mut(s.active_mut().unwrap().doc_mut());
    let fmt = doc.pixel_format();
    if let Some(surface) = doc.layer_mut(edge).and_then(Layer::surface_mut) {
        surface.fill_rect(Rect::new(0, 0, 32, H), &photocraft_raster::from_rgba(&fmt, [0.0, 0.0, 0.0, 1.0]));
    }
    (s, edge)
}

fn new_blur_layer(s: &mut Session, radius: f64) -> LayerId {
    let made = s.execute("layer.newFilterLayer.blur.gaussianBlur", json!({ "radius": radius })).unwrap();
    LayerId(made["layer"].as_u64().unwrap())
}

/// Blurring the composite beneath it softens an edge on both sides and leaves flat areas alone, at
/// every depth.
#[test]
fn a_filter_layer_filters_the_composite_beneath_it() {
    install_renderer();
    for depth in SampleType::ALL {
        let edge = |d: &Document| black(d, "Edge", Rect::new(0, 0, 32, H));
        let plain = composite(&doc(depth, W, |d| vec![edge(d)]));
        let filtered = composite(&doc(depth, W, |d| vec![edge(d), blur(3.0)]));
        assert!(red(&filtered, 31, 20) > red(&plain, 31, 20) + 0.05, "{depth:?}: the black side lightens");
        assert!(red(&filtered, 32, 20) < red(&plain, 32, 20) - 0.05, "{depth:?}: the white side darkens");
        for x in [2, W - 3] {
            assert!((red(&filtered, x, 20) - red(&plain, x, 20)).abs() < 1e-3, "{depth:?}: x = {x} is far from the edge");
        }
    }
}

/// A filter that goes past black or white is clipped before it is mixed in where the document
/// stores integers: at 50% opacity the light side of a sharpened edge stays halfway to white at
/// most. A 32-bit document keeps the values past white.
#[test]
fn a_sharpening_filter_layer_clips_at_integer_depths() {
    install_renderer();
    for depth in SampleType::ALL {
        let d = doc(depth, W, |d| {
            let params = json!({ "amount": 300, "radius": 3 });
            let mut sharpen = Layer::new("Sharpen", LayerContent::Filter(FilterLayer { command: "filter.sharpen.unsharpMask".into(), params }));
            sharpen.opacity = 0.5;
            vec![solid(d, "Dark", Rect::new(0, 0, 32, H), [0.2; 3]), solid(d, "Light", Rect::new(32, 0, W, H), [0.8; 3]), sharpen]
        });
        let light = red(&composite(&d), 32, 20);
        if depth == SampleType::F32 {
            assert!(light > 0.92, "{depth:?}: values past white are kept: {light}");
        } else {
            assert!(light > 0.85 && light < 0.91, "{depth:?}: the result is clipped before the opacity mix: {light}");
        }
    }
}

/// The filter reads past each render tile: a render in small tiles is the whole-canvas render, for
/// a filter layer at the top level and one inside a group.
#[test]
fn small_tiles_render_what_one_tile_renders() {
    install_renderer();
    // The compositor works in f32 at every depth; each tile size takes another one.
    for (depth, tile) in [(SampleType::U8, 7), (SampleType::U16, 16), (SampleType::F32, 16)] {
        let d = doc(depth, W, |d| {
            vec![black(d, "Square", Rect::new(10, 6, 37, 29)), Layer::group("Group", vec![black(d, "Bar", Rect::new(44, 0, 50, H)), blur(2.0)]), blur(4.0)]
        });
        let whole = render_tiled(&d, d.bounds(), 4096);
        let diff = max_diff(&render_tiled(&d, d.bounds(), tile), &whole);
        assert!(diff < 1e-4, "{depth:?}, {tile} px tiles: {diff}");
    }
}

/// A Clarity layer beneath a filter layer reads past the tile as well: the filter's input there is
/// recomposited, not taken from the tile's own margin, where Clarity saw only part of its surroundings.
#[test]
fn a_filter_above_a_clarity_layer_does_not_seam() {
    install_renderer();
    // Both integer depths clip a filter's result; 32 bit does not.
    for depth in [SampleType::U8, SampleType::F32] {
        let d = doc(depth, 640, |d| {
            let bars = (0..16).map(|i| black(d, "Bar", Rect::new(i * 40, 0, i * 40 + 11, H)));
            let clarity = photocraft_doc::Adjustment::ClarityDehaze { clarity: -100.0, dehaze: 0.0 };
            bars.chain([Layer::new("Clarity", LayerContent::Adjustment(clarity)), blur(40.0)]).collect()
        });
        let whole = render_tiled(&d, d.bounds(), 4096);
        let diff = max_diff(&render_tiled(&d, d.bounds(), 64), &whole);
        assert!(diff < 1e-4, "{depth:?}: tiles differ from the whole canvas by {diff}");
    }
}

/// A render through a [`PrefixCache`] holds what a plain one does: with a filter layer at the top
/// level the cache is not resumed from, since the filter reads the root layers beneath it past each
/// tile's edge (x = 256), which a cached composite leaves out.
#[test]
fn a_prefix_cached_render_matches_the_plain_one() {
    install_renderer();
    let d = doc(SampleType::U8, 300, |d| vec![black(d, "Edge", Rect::new(0, 0, 252, H)), blur(4.0)]);
    let whole = render_tiled(&d, d.bounds(), 4096);
    let cache = PrefixCache::with_budget(PREFIX_CACHE_BYTES);
    for pass in 0..2 {
        let diff = max_diff(&render_cached(&d, d.bounds(), &cache), &whole);
        assert!(diff < 1e-4, "render {pass}: {diff}");
    }
}

/// Inside a group, a filter layer filters only the group's layers beneath it: an edge below the
/// group stays sharp.
#[test]
fn a_filter_layer_in_a_group_filters_only_the_group() {
    install_renderer();
    let layers = |with_blur: bool| {
        move |d: &Document| {
            let mut inside = vec![black(d, "Inside", Rect::new(40, 0, W, H))];
            if with_blur {
                inside.push(blur(3.0));
            }
            vec![black(d, "Outside", Rect::new(0, 0, 16, H)), Layer::group("Group", inside)]
        }
    };
    let plain = composite(&doc(SampleType::U8, W, layers(false)));
    let filtered = composite(&doc(SampleType::U8, W, layers(true)));
    for x in [15, 16] {
        assert!((red(&filtered, x, 20) - red(&plain, x, 20)).abs() < 1e-3, "x = {x}: the edge below the group stays sharp");
    }
    assert!(red(&filtered, 40, 20) > red(&plain, 40, 20) + 0.05, "the group's own edge softens");
}

/// Layer › New Filter Layer adds the layer in one history step without touching the pixels beneath
/// it, and Undo takes it away.
#[test]
fn new_filter_layer_is_one_step_and_rewrites_no_pixels() {
    let (mut s, edge) = edge_session();
    let before = s.active().unwrap().doc.clone();
    let steps = s.active().unwrap().history.past_len();
    let id = new_blur_layer(&mut s, 3.0);
    let after = s.active().unwrap().doc.clone();
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
    assert!(matches!(after.layer(id).map(|l| &l.content), Some(LayerContent::Filter(_))));
    assert_eq!(after.layer(edge), before.layer(edge), "the layer beneath keeps its pixels");
    assert!(red(&composite(&after), 31, 20) > red(&composite(&before), 31, 20) + 0.05);
    s.execute("edit.undo", json!({})).unwrap();
    assert!(s.active().unwrap().doc.layer(id).is_none());
}

/// A selection masks the new filter layer, as it masks a new adjustment layer: outside it the
/// composite is unchanged.
#[test]
fn a_selection_masks_a_new_filter_layer() {
    let (mut s, _) = edge_session();
    let plain = composite(&s.active().unwrap().doc);
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": W, "height": 16})).unwrap();
    new_blur_layer(&mut s, 2.0);
    let masked = composite(&s.active().unwrap().doc);
    assert!(red(&masked, 31, 4) > red(&plain, 31, 4) + 0.05, "inside the selection the edge softens");
    assert!((red(&masked, 31, 34) - red(&plain, 31, 34)).abs() < 1e-3, "outside it the edge stays sharp");
}

/// `layer.setFilterLayer` changes the filter's parameters in one history step; it refuses
/// parameters the filter refuses, and a layer that is not a filter layer.
#[test]
fn set_filter_layer_edits_the_filter_in_one_step() {
    let (mut s, edge) = edge_session();
    let id = new_blur_layer(&mut s, 1.0);
    let narrow = composite(&s.active().unwrap().doc);
    let steps = s.active().unwrap().history.past_len();
    s.execute("layer.setFilterLayer", json!({"layer": id.0, "params": {"radius": 6}})).unwrap();
    assert_eq!(s.active().unwrap().history.past_len(), steps + 1);
    let wide = composite(&s.active().unwrap().doc);
    assert!(red(&wide, 28, 20) > red(&narrow, 28, 20) + 0.02, "a larger radius reaches further from the edge");
    let doc = s.active().unwrap().doc.clone();
    assert!(s.execute("layer.setFilterLayer", json!({"layer": id.0, "params": {"radius": "wide"}})).is_err());
    assert!(s.execute("layer.setFilterLayer", json!({"layer": edge.0, "params": {"radius": 2}})).is_err());
    assert_eq!(s.active().unwrap().doc.layer(id), doc.layer(id), "a refused edit changes nothing");
}

/// A filter layer stores the values it renders: scripted numbers past the dialog's range are kept at
/// its limits, when the layer is made and when its parameters are replaced.
#[test]
fn filter_layers_store_scripted_values_at_the_limits() {
    let (mut s, _) = edge_session();
    let stored = |s: &Session, id: LayerId| match &s.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Filter(f) => f.params.clone(),
        _ => panic!("not a filter layer"),
    };
    let made = s.execute("layer.newFilterLayer.sharpen.unsharpMask", json!({"amount": 1, "radius": 1001, "threshold": -5})).unwrap();
    let id = LayerId(made["layer"].as_u64().unwrap());
    let p = stored(&s, id);
    assert_eq!((p["radius"].as_f64(), p["threshold"].as_f64()), (Some(1000.0), Some(0.0)));
    s.execute("layer.setFilterLayer", json!({"layer": id.0, "params": {"amount": 600, "radius": 2}})).unwrap();
    let p = stored(&s, id);
    assert_eq!((p["amount"].as_f64(), p["radius"].as_f64()), (Some(500.0), Some(2.0)));
    let made = s.execute("layer.newFilterLayer.noise.dustAndScratches", json!({"radius": 600, "threshold": 300})).unwrap();
    let p = stored(&s, LayerId(made["layer"].as_u64().unwrap()));
    assert_eq!((p["radius"].as_f64(), p["threshold"].as_f64()), (Some(500.0), Some(255.0)));
}

/// An edit beneath a filter layer can change pixels past its own bounds, so the whole canvas is
/// redrawn; a step that changes no pixels still redraws nothing.
#[test]
fn an_edit_beneath_a_filter_layer_redraws_the_canvas() {
    let d = doc(SampleType::U8, W, |d| vec![black(d, "Dot", Rect::new(30, 18, 31, 19)), blur(4.0)]);
    let mut edited = d.clone();
    edited.layers[1].surface_mut().unwrap().write_pixel(5, 5, &[0.0, 0.0, 0.0, 1.0]);
    let damage = crate::damage::step_damage(&d, &edited);
    assert!(damage.is_none_or(|r| r.contains_rect(&d.bounds())), "{damage:?}");
    assert_eq!(crate::damage::step_damage(&d, &d.clone()), Some(Rect::EMPTY));
}

/// A filter layer filters its whole stack beneath it: Create Clipping Mask refuses it rather than
/// leave it drawing nothing.
#[test]
fn create_clipping_mask_refuses_a_filter_layer() {
    let (mut s, _) = edge_session();
    let id = new_blur_layer(&mut s, 2.0);
    assert!(s.execute("layer.createClippingMask", json!({"layer": id.0})).is_err());
    assert!(!s.active().unwrap().doc.layer(id).unwrap().clipped);
}

/// `layer.setProps` refuses to clip a filter layer as Create Clipping Mask does, also as one of
/// several layers, and a refused call changes none of them. The layer's other properties, and
/// `"clipped": false`, still go through.
#[test]
fn set_props_refuses_to_clip_a_filter_layer() {
    let (mut s, edge) = edge_session();
    let id = new_blur_layer(&mut s, 2.0);
    let before = s.active().unwrap().doc.clone();
    let steps = s.active().unwrap().history.past_len();
    let refusal = s.execute("layer.createClippingMask", json!({"layer": id.0})).unwrap_err().to_string();
    for params in [json!({"clipped": true}), json!({"layers": [edge.0, id.0], "clipped": true, "opacity": 0.5})] {
        let refused = s.execute("layer.setProps", params.clone()).map_err(|e| e.to_string());
        assert_eq!(refused, Err(refusal.clone()), "{params}");
    }
    let st = s.active().unwrap();
    assert!(st.doc.layers == before.layers, "a refused call changes no layer");
    assert_eq!(st.history.past_len(), steps, "a refused call adds no History step");
    s.execute("layer.setProps", json!({"layer": id.0, "clipped": false, "opacity": 0.5})).unwrap();
    assert!(s.active().unwrap().doc.layer(id).unwrap().opacity < 1.0);
}

/// The refusal comes before a floating selection drops: dropping it would add a Move step and
/// discard the redo states.
#[test]
fn set_props_refusing_a_filter_layer_leaves_a_floating_selection_floating() {
    let (mut s, edge) = edge_session();
    let id = new_blur_layer(&mut s, 2.0);
    s.execute("layer.select", json!({"layer": edge.0})).unwrap();
    s.execute("select.rect", json!({"x": 4, "y": 4, "width": 8, "height": 8})).unwrap();
    s.execute("select.float", json!({"dx": 10})).unwrap();
    let steps = s.active().unwrap().history.past_len();
    assert!(s.execute("layer.setProps", json!({"layer": id.0, "clipped": true})).is_err());
    let st = s.active().unwrap();
    assert!(crate::float_cmds::floating(st).is_some(), "the piece still floats");
    assert_eq!(st.history.past_len(), steps, "no Move step");
}

/// A pixel layer, opaque `rgb` over `rect` and transparent elsewhere.
fn solid(d: &Document, name: &str, rect: Rect, rgb: [f32; 3]) -> Layer {
    let mut l = Layer::raster(name, d.pixel_format());
    if let Some(s) = l.surface_mut() {
        s.fill_rect(rect, &photocraft_raster::from_rgba(&d.pixel_format(), [rgb[0], rgb[1], rgb[2], 1.0]));
    }
    l
}

/// Stacked filter layers render the same in small tiles as in one. That a tile never inherits the
/// nesting of the thread it runs on is checked in the compositor
/// (`a_tile_does_not_inherit_the_nesting_of_its_thread`).
#[test]
fn stacked_filter_layers_render_the_same_tiled() {
    install_renderer();
    let d = doc(SampleType::U8, W, |d| {
        let mut v = vec![black(d, "Square", Rect::new(10, 6, 37, 29))];
        v.extend((0..3).map(|_| blur(3.0)));
        v
    });
    let whole = render_tiled(&d, d.bounds(), 4096);
    let diff = max_diff(&render_tiled(&d, d.bounds(), 7), &whole);
    assert!(diff < 1e-4, "{diff}");
}

/// Over a transparent backdrop (the bottom of a group) a Multiply filter layer shows its result's
/// colour: a red square's blurred halo stays red instead of turning grey.
#[test]
fn a_multiply_filter_layer_keeps_its_colour_over_nothing() {
    install_renderer();
    let d = doc(SampleType::U8, W, |d| {
        let mut multiply = blur(3.0);
        multiply.blend = photocraft_color::BlendMode::Multiply;
        vec![Layer::group("Group", vec![solid(d, "Red", Rect::new(20, 10, 40, 30), [1.0, 0.0, 0.0]), multiply])]
    });
    let out = composite(&d);
    let halo = out.get(41, 20);
    assert!(halo[1] < 0.98, "the blur spreads past the square: {halo:?}");
    assert!(halo[0] > halo[1] + 0.05, "the halo is red, not grey: {halo:?}");
}

/// A filter layer's channel restrictions hold its result back as they hold back a pixel layer's:
/// with red and green excluded, only blue softens at the edge.
#[test]
fn channel_restrictions_hold_back_a_filter_layer() {
    install_renderer();
    let edge = |d: &Document| black(d, "Edge", Rect::new(0, 0, 32, H));
    let plain = composite(&doc(SampleType::U8, W, |d| vec![edge(d)]));
    let mut restricted = blur(3.0);
    restricted.excluded_channels = 0b011;
    let out = composite(&doc(SampleType::U8, W, |d| vec![edge(d), restricted]));
    let (before, after) = (plain.get(31, 20), out.get(31, 20));
    assert!((after[0] - before[0]).abs() < 1e-3 && (after[1] - before[1]).abs() < 1e-3, "red and green stay: {after:?}");
    assert!(after[2] > before[2] + 0.05, "blue softens: {after:?}");
}

/// Blend If's Underlying Layer range holds back a filter layer: with the dark tones below hidden,
/// the black side of the edge stays black while the white side darkens.
#[test]
fn blend_if_holds_back_a_filter_layer() {
    install_renderer();
    let edge = |d: &Document| black(d, "Edge", Rect::new(0, 0, 32, H));
    let plain = composite(&doc(SampleType::U8, W, |d| vec![edge(d)]));
    let mut light_only = blur(3.0);
    let under = photocraft_doc::BlendRange { black: [128, 128], white: [255, 255] };
    light_only.blend_if.ranges = vec![[photocraft_doc::BlendRange::FULL, under]];
    let out = composite(&doc(SampleType::U8, W, |d| vec![edge(d), light_only]));
    assert!((red(&out, 31, 20) - red(&plain, 31, 20)).abs() < 1e-3, "over black the filter is hidden");
    assert!(red(&out, 32, 20) < red(&plain, 32, 20) - 0.05, "over white it shows");
}

/// A new filter layer under a clipped layer is not clipped: it goes above the clipping group, which
/// keeps its base, and it filters what is beneath it.
#[test]
fn a_new_filter_layer_is_never_clipped() {
    install_renderer();
    let (mut s, edge) = edge_session();
    s.execute("layer.new.layer", json!({"name": "Clip"})).unwrap();
    let clip = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.createClippingMask", json!({"layer": clip.0})).unwrap();
    assert!(s.active().unwrap().doc.layer(clip).unwrap().clipped);
    s.execute("layer.select", json!({"layer": edge.0})).unwrap();
    let plain = composite(&s.active().unwrap().doc);
    let id = new_blur_layer(&mut s, 3.0);
    let doc = s.active().unwrap().doc.clone();
    let order: Vec<_> = doc.layers.iter().map(|l| l.id).collect();
    let at = |id: LayerId| order.iter().position(|&l| l == id).unwrap();
    assert!(!doc.layer(id).unwrap().clipped, "the filter layer is not clipped");
    assert!(doc.layer(clip).unwrap().clipped && at(edge) < at(clip) && at(clip) < at(id), "{order:?}");
    assert!(red(&composite(&doc), 31, 20) > red(&plain, 31, 20) + 0.05, "it filters the composite beneath it");
}

/// A new filter layer takes a `"path"` that masks it, as a new adjustment layer does: the path is
/// its vector mask, not a filter parameter.
#[test]
fn a_path_masks_a_new_filter_layer() {
    let (mut s, _) = edge_session();
    s.edit("path", |doc, _| {
        doc.work_path = Some(photocraft_vector::shapes::rect(0.0, 0.0, 64.0, 16.0));
        Ok(())
    })
    .unwrap();
    let made = s.execute("layer.newFilterLayer.blur.gaussianBlur", json!({"radius": 2, "path": "work"})).unwrap();
    let l = s.active().unwrap().doc.layer(LayerId(made["layer"].as_u64().unwrap())).unwrap().clone();
    assert!(l.vector_mask.is_some(), "the path is the layer's vector mask");
    let LayerContent::Filter(f) = &l.content else { panic!("not a filter layer") };
    assert!(f.params.get("path").is_none(), "{}", f.params);
}

/// `layer.setFilterLayer` without parameters is refused instead of resetting the filter to its
/// defaults.
#[test]
fn set_filter_layer_needs_its_parameters() {
    let (mut s, _) = edge_session();
    let id = new_blur_layer(&mut s, 5.0);
    let before = s.active().unwrap().doc.layer(id).cloned();
    assert!(s.execute("layer.setFilterLayer", json!({"layer": id.0})).is_err());
    assert!(s.execute("layer.setFilterLayer", json!({"layer": id.0, "params": 3})).is_err());
    assert_eq!(s.active().unwrap().doc.layer(id).cloned(), before);
}

/// A filter layer has no pixels: Background from Layer refuses it, and Layer Content Options opens
/// its filter's editor.
#[test]
fn a_filter_layer_is_not_a_background_and_has_content_options() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": W, "height": H, "background": "transparent"})).unwrap();
    new_blur_layer(&mut s, 2.0);
    let refused = s.execute("layer.new.backgroundFromLayer", json!({})).unwrap_err().to_string();
    assert!(refused.to_lowercase().contains("filter layer"), "{refused}");
    let r = s.execute("layer.layerContentOptions", json!({})).unwrap();
    assert_eq!(r["editor"], json!("filter:filter.blur.gaussianBlur"));
}

/// Converting layers with a filter layer to a Smart Object keeps the contents on the whole canvas:
/// cropped to the pixels, Mosaic's grid and a blur's canvas edges would move and the contents would
/// render other pixels than the Smart Object's cached composite.
#[test]
fn smart_object_contents_keep_a_filter_layers_canvas() {
    install_renderer();
    let d = doc(SampleType::U8, W, |d| {
        let mosaic = FilterLayer { command: "filter.pixelate.mosaic".into(), params: json!({ "cellSize": 8 }) };
        vec![black(d, "Square", Rect::new(13, 9, 30, 25)), Layer::new("Mosaic", LayerContent::Filter(mosaic))]
    });
    let layers = d.layers[1..].to_vec();
    let smart = crate::cmd::smart_cmds::layers_to_smart(&d, "Square", layers).unwrap();
    let LayerContent::Smart(so) = &smart.content else { panic!("not a Smart Object") };
    assert_eq!((so.transform.m[4], so.transform.m[5]), (0.0, 0.0), "the contents are not shifted");
}

/// A pass-through group clipped to a layer and holding a filter layer renders isolated, as it does
/// unclipped: the filter reads only the group's own layers, so an adjustment and a blur over
/// nothing inside it leave the base's pixels as they are.
#[test]
fn a_clipped_group_with_a_filter_layer_filters_only_the_group() {
    install_renderer();
    let base = |d: &Document| black(d, "Edge", Rect::new(0, 0, 32, H));
    let plain = composite(&doc(SampleType::U8, W, |d| vec![base(d)]));
    let out = composite(&doc(SampleType::U8, W, |d| {
        let invert = Layer::new("Invert", LayerContent::Adjustment(photocraft_doc::Adjustment::Invert));
        let mut group = Layer::group("Group", vec![invert, blur(3.0)]);
        group.clipped = true;
        vec![base(d), group]
    }));
    for x in [10, 31, 32] {
        assert!((red(&out, x, 20) - red(&plain, x, 20)).abs() < 1e-3, "x = {x}: the base keeps its pixels");
    }
}

/// A filter layer moved directly under a clipped layer is not clipped: it goes above that clipping
/// group, which keeps its base, as a new filter layer does.
#[test]
fn a_filter_layer_moved_into_a_clipping_group_goes_above_it() {
    let (mut s, edge) = edge_session();
    s.execute("layer.new.layer", json!({"name": "Clip"})).unwrap();
    let clip = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.createClippingMask", json!({"layer": clip.0})).unwrap();
    let id = new_blur_layer(&mut s, 3.0);
    s.execute("layer.moveTo", json!({"layer": id.0, "target": clip.0, "position": "below"})).unwrap();
    let doc = s.active().unwrap().doc.clone();
    let order: Vec<_> = doc.layers.iter().map(|l| l.id).collect();
    let at = |id: LayerId| order.iter().position(|&l| l == id).unwrap();
    assert!(!doc.layer(id).unwrap().clipped, "the filter layer is not clipped");
    assert!(doc.layer(clip).unwrap().clipped && at(edge) < at(clip) && at(clip) < at(id), "the clipping group keeps its base: {order:?}");
}

/// A filter layer moved into a clipping group with the layer above it keeps that layer above it:
/// the moved block goes above the clipping group in its own order, and the group keeps its base.
#[test]
fn a_filter_layer_moved_into_a_clipping_group_keeps_the_layers_above_it() {
    let (mut s, edge) = edge_session();
    s.execute("layer.new.layer", json!({"name": "Clip"})).unwrap();
    let clip = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.createClippingMask", json!({"layer": clip.0})).unwrap();
    let id = new_blur_layer(&mut s, 3.0);
    s.execute("layer.new.layer", json!({"name": "Over"})).unwrap();
    let over = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.moveTo", json!({"layers": [id.0, over.0], "target": clip.0, "position": "below"})).unwrap();
    let doc = s.active().unwrap().doc.clone();
    let order: Vec<_> = doc.layers.iter().map(|l| l.id).collect();
    let at = |id: LayerId| order.iter().position(|&l| l == id).unwrap();
    assert!(at(id) < at(over), "the filter stays below the layer moved with it: {order:?}");
    assert!(!doc.layer(id).unwrap().clipped, "the filter layer is not clipped");
    assert!(!doc.layer(over).unwrap().clipped, "the layer above the filter does not clip to it");
    assert!(doc.layer(clip).unwrap().clipped && at(edge) < at(clip) && at(clip) < at(id), "the clipping group keeps its base: {order:?}");
}

/// A shape reaching past the canvas under a filter layer: the contents still render the picture that was converted.
#[test]
fn smart_object_contents_match_the_picture_with_a_shape_past_the_canvas() {
    install_renderer();
    let mut s = crate::session();
    s.execute("file.new", json!({"width": W, "height": H, "background": "transparent"})).unwrap();
    s.execute("shape.create", json!({"kind": "ellipse", "rect": [-13, -9, 50, 40], "fill": "#e53532"})).unwrap();
    s.execute("layer.newFilterLayer.pixelate.mosaic", json!({"cellSize": 8})).unwrap();
    let d = s.active().unwrap().doc.clone();
    let before = composite(&d);
    let smart = crate::cmd::smart_cmds::layers_to_smart(&d, "Shape", d.layers.to_vec()).unwrap();
    let LayerContent::Smart(so) = &smart.content else { panic!("not a Smart Object") };
    let photocraft_doc::SmartSource::Embedded { file_name, bytes } = &so.source else { panic!("not embedded") };
    let inner = crate::cmd::smart_cmds::decode_source(file_name, bytes).unwrap();
    let (x, y) = (so.transform.m[4] as i32, so.transform.m[5] as i32);
    let mut cold = render(&inner, Rect::from_xywh(-x, -y, W as u32, H as u32));
    cold.rect = d.bounds();
    assert!(max_diff(&cold, &before) <= 1.0 / 255.0, "the contents render the converted picture");
}

/// A failing filter (such as an authorization refusal) surfaces its error through
/// `EngineFilters::apply`, `try_render`, and `try_render_bands` instead of silently leaving the
/// filter layer without effect; an unoffered filter still returns `Ok(None)`.
#[test]
fn a_failing_filter_surfaces_error_instead_of_unfiltered_pixels() {
    use photocraft_compose::filter_layer::FilterLayerRenderer;
    use photocraft_compose::{RenderBandsError, RenderError, try_render, try_render_bands};

    install_renderer();
    let d = doc(SampleType::U8, W, |d| vec![black(d, "Edge", Rect::new(0, 0, 32, H)), blur(3.0)]);
    let filter = FilterLayer { command: "filter.blur.gaussianBlur".into(), params: json!({ "radius": 3.0 }) };
    let input = Buffer::filled(Rect::new(0, 0, 8, 8), [1.0; 4]);

    let _gate = crate::jobs::render_authorization_scope(Some(|id, _| Err(crate::EngineError::Other(format!("denied {id}")))));

    let direct = super::ENGINE_FILTERS.apply(&filter, &input, d.bounds());
    assert!(matches!(direct, Err(ref msg) if msg.contains("denied filter.blur.gaussianBlur")), "direct apply must surface error: {direct:?}");

    let rendered = try_render(&d, d.bounds());
    assert!(
        matches!(rendered, Err(RenderError::Filter(ref msg)) if msg.contains("denied filter.blur.gaussianBlur")),
        "try_render must surface error: {rendered:?}"
    );

    let mut delivered = 0usize;
    let banded = try_render_bands(&d, d.bounds(), 0, |_| {
        delivered += 1;
        Ok::<(), ()>(())
    });
    assert!(
        matches!(banded, Err(RenderBandsError::Filter(ref msg)) if msg.contains("denied filter.blur.gaussianBlur")),
        "try_render_bands must surface error: {banded:?}"
    );
    assert_eq!(delivered, 0, "a failing filter must not deliver unfiltered bands");

    let exported = photocraft_io::export_flat(&d, photocraft_codecs::Format::Png, &photocraft_io::ExportOptions::default());
    assert!(
        matches!(exported, Err(photocraft_io::IoError::Render(photocraft_io::RenderError::Execution(ref msg))) if msg.contains("denied filter.blur.gaussianBlur")),
        "export_flat must surface filter error instead of exporting unfiltered pixels: {exported:?}"
    );

    let saved = photocraft_io::document_to_psd_with(&d, &photocraft_io::PsdExportOptions::default());
    assert!(
        matches!(saved, Err(photocraft_io::IoError::Render(photocraft_io::RenderError::Execution(ref msg))) if msg.contains("denied filter.blur.gaussianBlur")),
        "a PSD save with Maximize Compatibility must surface the filter error instead of writing an unfiltered merged image: {saved:?}"
    );

    // An unoffered filter is a non-error skip (`Ok(None)`), leaving the backdrop unchanged.
    let unoffered = FilterLayer { command: "filter.distort.twirl".into(), params: json!({}) };
    assert_eq!(super::ENGINE_FILTERS.apply(&unoffered, &input, d.bounds()), Ok(None));
}
