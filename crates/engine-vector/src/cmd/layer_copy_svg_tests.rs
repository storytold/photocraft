//! #18300: Layer › Copy SVG writes the active layer as SVG text, as measured in the reference application, with the
//! numbers written correctly (60 is `60.000`) and paragraph text once.

use photocraft_doc::{Layer, LayerContent, LayerId, LayerMask, Subpath};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use super::ID;
use crate::Session;

/// A 400 × 300 RGB document at 72 ppi.
fn document() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300})).unwrap();
    s
}

fn shape(s: &mut Session, params: Value) -> u64 {
    s.execute("shape.create", params).unwrap()["layer"].as_u64().unwrap()
}

/// The 60 × 40 red rectangle at (10, 20) most cases start from.
fn rectangle(s: &mut Session) -> u64 {
    shape(s, json!({"rect": [10, 20, 60, 40], "fill": "#ff0000"}))
}

fn copy(s: &mut Session) -> String {
    s.execute(ID, json!({})).unwrap()["svg"].as_str().unwrap().to_string()
}

fn copy_layer(s: &mut Session, id: u64) -> String {
    s.execute(ID, json!({"layer": id})).unwrap()["svg"].as_str().unwrap().to_string()
}

/// The `width` and `height` of the `<svg>` element, in px.
fn size(svg: &str) -> (u32, u32) {
    let header = svg.lines().next().unwrap();
    let read = |key: &str| header.split(&format!("{key}=\"")).nth(1).unwrap().split("px\"").next().unwrap().parse().unwrap();
    (read("width"), read("height"))
}

/// The `d` of each `<path>`, in order.
fn paths(svg: &str) -> Vec<String> {
    svg.lines().filter_map(|l| l.strip_prefix("d=\"")).map(|d| d.trim_end_matches("\"/>").to_string()).collect()
}

/// Well-formed XML, so any SVG reader takes it.
fn assert_well_formed(svg: &str) {
    let parsed = craft_xml::Options::local().strict().parse(svg.as_bytes());
    assert!(parsed.is_ok_and(|root| root.name == "svg"), "not well-formed SVG:\n{svg}");
}

/// Measured: a rectangle is one path from its top-left, clockwise, three decimals each, with the header's px size
/// and coordinates from the bounds' top-left. LF line endings and no newline after `</svg>`.
#[test]
fn a_rectangle_is_one_path_from_its_top_left_clockwise() {
    let mut s = document();
    rectangle(&mut s);
    let svg = copy(&mut s);
    assert_eq!(
        svg,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"60px\" height=\"40px\">\n\
         <path fill-rule=\"evenodd\" fill=\"rgb(255, 0, 0)\"\n\
         d=\"M0.000,0.000 L60.000,0.000 L60.000,40.000 L0.000,40.000 L0.000,0.000 Z\"/>\n\
         </svg>"
    );
    assert!(!svg.contains('\r'), "LF line endings");
    assert_well_formed(&svg);
}

/// The same outline drawn the other way round, from another corner, writes the same data.
#[test]
fn a_path_drawn_anticlockwise_from_another_corner_writes_the_same_data() {
    let mut s = document();
    let id = rectangle(&mut s);
    let drawn = copy(&mut s);
    s.edit("redraw", |doc, _| {
        let LayerContent::Shape(sh) = &mut doc.layer_mut(LayerId(id)).unwrap().content else { panic!("not a shape layer") };
        sh.path.subpaths = vec![Subpath::polygon(&[(70.0, 60.0), (70.0, 20.0), (10.0, 20.0), (10.0, 60.0)])];
        sh.live = None;
        Ok(())
    })
    .unwrap();
    assert_eq!(copy(&mut s), drawn);
}

/// Measured: an ellipse starts at its top centre and runs clockwise in four curves.
#[test]
fn an_ellipse_starts_at_its_top_centre_with_four_curves_clockwise() {
    let mut s = document();
    shape(&mut s, json!({"kind": "ellipse", "rect": [10, 20, 60, 40], "fill": "#ff0000"}));
    let d = paths(&copy(&mut s)).remove(0);
    assert!(d.starts_with("M30.000,0.000 C"), "{d}");
    assert_eq!(d.matches('C').count(), 4, "{d}");
    // Clockwise on screen: the first curve ends at the right-hand point.
    assert!(d.split(" C").nth(1).unwrap().ends_with(" 60.000,20.000"), "{d}");
    assert!(d.ends_with(" 30.000,0.000 Z"), "{d}");
}

/// Measured: stroke, stroke-width, stroke-linecap, stroke-linejoin, fill-opacity, opacity, fill, in that order, the
/// opacities as 8-bit values over 255; the stroke widens the bounds and the blend mode is not written.
#[test]
fn stroke_and_opacities_come_in_the_measured_order() {
    let mut s = document();
    let plain = {
        rectangle(&mut s);
        size(&copy(&mut s))
    };
    let id = shape(&mut s, json!({"rect": [10, 20, 60, 40], "fill": "#ff0000", "stroke": {"width": 4, "color": "#0000ff", "cap": "round", "join": "bevel"}}));
    s.execute("layer.setProps", json!({"layer": id, "blend": "Multiply"})).unwrap();
    s.edit("opacities", |doc, _| {
        let l = doc.layer_mut(LayerId(id)).unwrap();
        (l.opacity, l.fill_opacity) = (0.5, 0.7);
        Ok(())
    })
    .unwrap();
    let svg = copy(&mut s);
    assert!(
        svg.contains(
            "<path fill-rule=\"evenodd\" stroke=\"rgb(0, 0, 255)\" stroke-width=\"4px\" stroke-linecap=\"round\" stroke-linejoin=\"bevel\" \
             fill-opacity=\"0.702\" opacity=\"0.502\" fill=\"rgb(255, 0, 0)\"\n"
        ),
        "{svg}"
    );
    assert!(!svg.contains("multiply") && !svg.contains("blend"), "no blend mode: {svg}");
    let stroked = size(&svg);
    // A centred stroke shows half its width outside the outline, on each side.
    assert_eq!(stroked, (plain.0 + 4, plain.1 + 4), "the stroke's pixels widen the bounds");
}

/// Measured: a pixel mask leaves the path whole and only shrinks the bounds to what it shows.
#[test]
fn a_pixel_mask_crops_the_bounds_not_the_path() {
    let mut s = document();
    let id = rectangle(&mut s);
    let whole = copy(&mut s);
    s.edit("mask", |doc, _| {
        let mut mask = LayerMask::hide_all();
        mask.surface.fill_rect(Rect::new(0, 0, 40, 300), &[1.0]);
        doc.layer_mut(LayerId(id)).unwrap().mask = Some(mask);
        Ok(())
    })
    .unwrap();
    let masked = copy(&mut s);
    assert_eq!(paths(&masked), paths(&whole), "the full path");
    let (shown, all) = (size(&masked), size(&whole));
    assert!(shown.0 < all.0 && shown.1 == all.1, "narrower bounds: {shown:?} vs {all:?}");
}

/// Measured: a Drop Shadow is a filter in `<defs>` and the element sits in a `<g>` that uses it; the bounds take
/// the shadow in, which falls away from the light.
#[test]
fn a_drop_shadow_is_a_filter_around_the_element() {
    let mut s = document();
    rectangle(&mut s);
    let plain = copy(&mut s);
    s.execute("layer.layerStyle.dropShadow", json!({"distance": 10, "size": 4})).unwrap();
    let svg = copy(&mut s);
    let defs = svg.find("<defs>\n<filter id=\"Filter_0\" filterUnits=\"userSpaceOnUse\">").expect("a filter in defs");
    let group = svg.find("<g filter=\"url(#Filter_0)\">\n<path ").expect("the path in a group using it");
    assert!(defs < group && svg.contains("\"/>\n</g>\n</svg>"), "{svg}");
    for part in ["<feOffset in=\"SourceAlpha\"", "<feGaussianBlur", "<feFlood flood-color=", "<feComponentTransfer", "<feMergeNode in=\"SourceGraphic\"/>"] {
        assert!(svg.contains(part), "{part}: {svg}");
    }
    // The default light, 120°, comes from the top left: the shadow falls right and down.
    let offset = svg.split("<feOffset ").nth(1).unwrap();
    assert!(!offset.contains("dx=\"-") && !offset.contains("dy=\"-") && !offset.contains("dx=\"0.000\""), "{offset}");
    let (with, without) = (size(&svg), size(&plain));
    assert!(with.0 > without.0 && with.1 > without.1, "the shadow widens the bounds: {with:?} vs {without:?}");
    assert_well_formed(&svg);
}

/// Measured: a pixel layer is an `<image>` at its bounds with an empty PNG data URI; the Background is the canvas.
#[test]
fn pixel_layers_and_the_background_are_empty_images() {
    let mut s = document();
    let background = s.active().unwrap().doc.layers[0].id.0;
    let svg = copy_layer(&mut s, background);
    assert_eq!(size(&svg), (400, 300));
    assert!(svg.contains("<image x=\"0px\" y=\"0px\" width=\"400px\" height=\"300px\" xlink:href=\"data:image/png;base64,\"/>\n"), "{svg}");
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(100, 80, 300, 220), &[0.2, 0.4, 0.8, 1.0]);
        Ok(())
    })
    .unwrap();
    let svg = copy(&mut s);
    assert_eq!(size(&svg), (200, 140));
    assert!(svg.contains("<image x=\"0px\" y=\"0px\" width=\"200px\" height=\"140px\" xlink:href=\"data:image/png;base64,\"/>\n"), "{svg}");
    assert_well_formed(&svg);
    // A clear pixel that keeps a colour, as an imported PNG's do, shows nothing and leaves the bounds alone.
    s.edit("clear red", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 1, 1), &[1.0, 0.0, 0.0, 0.0]);
        Ok(())
    })
    .unwrap();
    assert_eq!(size(&copy(&mut s)), (200, 140));
}

/// Moves the root layers `ids` into a new group at the top, in that order (bottom first), and returns its id.
fn group_of(s: &mut Session, ids: &[u64]) -> u64 {
    s.edit("group", |doc, _| {
        let children: Vec<Layer> = ids
            .iter()
            .map(|id| {
                let at = doc.layers.iter().position(|l| l.id == LayerId(*id)).unwrap();
                doc.layers.remove(at)
            })
            .collect();
        let group = Layer::group("Group 1", children);
        let id = group.id.0;
        doc.layers.push(group);
        Ok(id)
    })
    .unwrap()
}

/// Not measured: a group's own Drop Shadow wraps its children's elements in one filtered `<g>`.
#[test]
fn a_groups_own_drop_shadow_wraps_its_children() {
    let mut s = document();
    let a = rectangle(&mut s);
    let b = shape(&mut s, json!({"rect": [100, 20, 30, 30], "fill": "#0000ff"}));
    let group = group_of(&mut s, &[a, b]);
    s.execute("layer.select", json!({"layer": group})).unwrap();
    s.execute("layer.layerStyle.dropShadow", json!({"distance": 10, "size": 4})).unwrap();
    let svg = copy_layer(&mut s, group);
    assert_eq!(svg.matches("<g filter=\"url(#Filter_0)\">").count(), 1, "{svg}");
    let inside = svg.split("<g filter=\"url(#Filter_0)\">\n").nth(1).unwrap();
    assert_eq!(inside.matches("<path ").count(), 2, "both children inside it: {svg}");
    assert!(inside.ends_with("</g>\n</svg>"), "{svg}");
    assert_well_formed(&svg);
}

/// Not measured: a stroke's own opacity and the alpha of a fill colour reach the SVG; a stroke at 0 % draws nothing.
#[test]
fn stroke_opacity_and_fill_alpha_are_written() {
    let mut s = document();
    shape(&mut s, json!({"rect": [10, 20, 60, 40], "fill": [1, 0, 0, 0.5], "stroke": {"width": 4, "color": "#0000ff", "opacity": 40}}));
    let svg = copy(&mut s);
    assert!(svg.contains(" stroke-opacity=\"0.400\""), "{svg}");
    assert!(svg.contains(" fill-opacity=\"0.502\""), "{svg}");
    let id = shape(&mut s, json!({"rect": [10, 20, 60, 40], "fill": "#ff0000", "stroke": {"width": 4, "color": "#0000ff", "opacity": 0}}));
    let svg = copy_layer(&mut s, id);
    assert!(!svg.contains("stroke"), "{svg}");
    assert_eq!(size(&svg), (60, 40), "nothing of the stroke shows");
}

/// Measured: a group writes its visible children bottom first, each on its own, with no wrapper; a hidden child is
/// left out, and a smart object writes nothing but still counts towards the bounds.
#[test]
fn a_group_writes_its_visible_children_bottom_first() {
    let mut s = document();
    let bottom = rectangle(&mut s);
    let hidden = shape(&mut s, json!({"rect": [20, 30, 10, 10], "fill": "#00ff00"}));
    let top = shape(&mut s, json!({"rect": [40, 40, 50, 50], "fill": "#0000ff"}));
    let pixels = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    s.edit("paint", |doc, _| {
        doc.layer_mut(LayerId(pixels)).unwrap().surface_mut().unwrap().fill_rect(Rect::new(300, 200, 320, 230), &[1.0, 1.0, 1.0, 1.0]);
        Ok(())
    })
    .unwrap();
    let smart = s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap();
    let pixel_layer = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    s.edit("paint", |doc, _| {
        doc.layer_mut(LayerId(pixel_layer)).unwrap().surface_mut().unwrap().fill_rect(Rect::new(50, 100, 60, 110), &[1.0, 1.0, 1.0, 1.0]);
        Ok(())
    })
    .unwrap();
    let group = s
        .edit("group", |doc, _| {
            let take = |doc: &mut photocraft_doc::Document, id: u64| {
                let at = doc.layers.iter().position(|l| l.id == LayerId(id)).unwrap();
                doc.layers.remove(at)
            };
            let mut children: Vec<Layer> = [bottom, hidden, top, smart, pixel_layer].into_iter().map(|id| take(doc, id)).collect();
            children[1].visible = false;
            let group = Layer::group("Group 1", children);
            let id = group.id;
            doc.layers.push(group);
            Ok(id.0)
        })
        .unwrap();
    let svg = copy_layer(&mut s, group);
    assert!(!svg.contains("<g"), "no wrapper: {svg}");
    assert!(!svg.contains("rgb(0, 255, 0)"), "the hidden child is left out: {svg}");
    let (red, blue) = (svg.find("rgb(255, 0, 0)").unwrap(), svg.find("rgb(0, 0, 255)").unwrap());
    let image = svg.find("<image").unwrap();
    assert!(red < blue && blue < image, "bottom first: {svg}");
    assert_eq!(svg.matches("<image").count(), 1, "the smart object writes nothing: {svg}");
    // From the rectangle's top-left (10, 20) to the smart object's bottom-right (320, 230).
    assert_eq!(size(&svg), (310, 210));
    assert!(svg.contains("<image x=\"40px\" y=\"80px\" width=\"10px\" height=\"10px\""), "the pixel layer at its offset: {svg}");
    assert_well_formed(&svg);
}

/// Measured: type is a `<text>` with its font and px size at its baseline, black outside and the run's colour on a
/// `<tspan>`, spaces as `&#32;`.
#[test]
fn point_type_is_text_with_the_run_colour_on_a_tspan() {
    let mut s = document();
    s.execute("type.create", json!({"x": 20, "y": 60, "text": "Hi there", "size": 24, "color": "#1e90ff"})).unwrap();
    let svg = copy(&mut s);
    let text = svg.lines().find(|l| l.starts_with("<text ")).unwrap_or_else(|| panic!("{svg}"));
    assert!(text.starts_with("<text kerning=\"auto\" font-family=\""), "{text}");
    assert!(text.contains(" font-size=\"24px\" ") && text.contains(" fill=\"#000000\">"), "{text}");
    assert!(text.ends_with("<tspan fill=\"#1e90ff\">Hi&#32;there</tspan></text>"), "{text}");
    // The baseline sits inside the type's bounds, below their top.
    let y: f64 = text.split(" y=\"").nth(1).unwrap().split("px\"").next().unwrap().parse().unwrap();
    assert!(y > 0.0 && y <= f64::from(size(&svg).1), "baseline {y} in {svg}");
    assert_well_formed(&svg);
}

/// Measured: paragraph type has a `<tspan>` per line, each next line at the left edge one line lower; unlike the
/// reference, the text is written once.
#[test]
fn paragraph_type_has_a_tspan_per_line_and_its_text_once() {
    let mut s = document();
    let words = "one two three four five six seven eight";
    s.execute("type.create", json!({"box": [20, 20, 90, 200], "text": words, "size": 18})).unwrap();
    let svg = copy(&mut s);
    let lines = svg.matches("<tspan").count();
    assert!(lines > 1, "the narrow box wraps: {svg}");
    assert_eq!(svg.matches(" x=\"0px\" dy=\"1.2em\"").count(), lines - 1, "{svg}");
    let written: Vec<&str> = svg.split("<tspan").skip(1).filter_map(|t| t.split_once('>')?.1.split("</tspan>").next()).collect();
    let written = written.join(" ").replace("&#32;", " ");
    assert_eq!(written.split_whitespace().collect::<Vec<_>>(), words.split(' ').collect::<Vec<_>>(), "each word once, in order: {svg}");
    assert_well_formed(&svg);
    // A shadow cast to the left widens the bounds but doesn't move the next lines away from the first.
    let first_to_next = |svg: &str| {
        let read = |t: &str| t.split("px\"").next().unwrap().parse::<f64>().unwrap();
        let first = read(svg.split("<text ").nth(1).unwrap().split(" x=\"").nth(1).unwrap());
        let next = read(svg.split(" dy=\"1.2em\"").next().unwrap().rsplit(" x=\"").next().unwrap());
        next - first
    };
    let plain = first_to_next(&svg);
    let paragraph = s.active().unwrap().active_layer.unwrap().0;
    s.execute("layer.layerStyle.dropShadow", json!({"useGlobalLight": false, "angle": 0, "distance": 20, "size": 0})).unwrap();
    let shadowed = copy(&mut s);
    assert!(size(&shadowed).0 > size(&svg).0, "the shadow widens the bounds: {shadowed}");
    assert!((first_to_next(&shadowed) - plain).abs() < 1e-9, "{shadowed}");
    // Inside a group whose bounds start further left, each next line starts at the paragraph's own left edge.
    let left = shape(&mut s, json!({"rect": [2, 150, 10, 10], "fill": "#ff0000"}));
    let group = group_of(&mut s, &[left, paragraph]);
    let svg = copy_layer(&mut s, group);
    let next: Vec<&str> = svg.split(" dy=\"1.2em\"").filter_map(|t| t.rsplit(" x=\"").next()).take(lines - 1).collect();
    assert_eq!(next.len(), lines - 1, "{svg}");
    assert!(next.iter().all(|x| *x != "0px\"" && x.ends_with("px\"")), "the paragraph's offset in the group, not 0: {svg}");
}

/// Running it changes nothing: the same document and no history state.
#[test]
fn copying_changes_nothing() {
    let mut s = document();
    rectangle(&mut s);
    let (doc, undo) = {
        let st = s.active().unwrap();
        (st.doc.clone(), st.history.undo_label().map(str::to_string))
    };
    copy(&mut s);
    let st = s.active().unwrap();
    assert!(st.doc == doc, "the document is unchanged");
    assert_eq!(st.history.undo_label().map(str::to_string), undo, "no history state");
}

/// Not measured: gradient fills, open paths and several subpaths still give well-formed SVG, never an error.
#[test]
fn unmeasured_shapes_still_give_well_formed_svg() {
    let mut s = document();
    shape(
        &mut s,
        json!({"rect": [10, 20, 60, 40], "fill": {"gradient": {"stops": [[0, "#ff0000"], [1, "#0000ff"]], "angle": 0, "scale": 100, "style": "linear", "reverse": false}}}),
    );
    let svg = copy(&mut s);
    assert!(svg.contains("fill=\"rgb(255, 0, 0)\""), "the first colour: {svg}");
    assert_well_formed(&svg);
    let id = shape(&mut s, json!({"kind": "star", "rect": [100, 100, 80, 80], "fill": "#ff0000", "stroke": {"width": 2, "color": "#000000"}}));
    s.edit("reshape", |doc, _| {
        let LayerContent::Shape(sh) = &mut doc.layer_mut(LayerId(id)).unwrap().content else { panic!("not a shape layer") };
        sh.path.subpaths.push(Subpath::polyline(&[(120.0, 120.0), (160.0, 150.0), (130.0, 170.0)]));
        sh.path.subpaths.push(Subpath::polygon(&[(130.0, 130.0), (140.0, 130.0), (140.0, 140.0)]));
        sh.live = None;
        Ok(())
    })
    .unwrap();
    let svg = copy(&mut s);
    let d = paths(&svg).remove(0);
    assert_eq!(d.matches('M').count(), 3, "every subpath: {d}");
    assert_eq!(d.matches('Z').count(), 2, "only the closed ones end with Z: {d}");
    assert_well_formed(&svg);
}

/// Measured: Copy SVG is enabled exactly when Copy CSS is.
#[test]
fn copy_svg_is_enabled_exactly_when_copy_css_is() {
    let css = crate::layer_css_cmds::ID;
    let mut s = document();
    let same = |s: &Session, case: &str| assert_eq!(s.is_enabled(ID), s.is_enabled(css), "{case}");
    same(&s, "the Background");
    let id = rectangle(&mut s);
    same(&s, "a shape");
    assert!(s.is_enabled(ID), "a shape");
    s.execute("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
    same(&s, "a hidden shape");
    assert!(!s.is_enabled(ID), "a hidden shape");
    assert!(s.execute(ID, json!({})).is_err(), "refused while greyed");
    s.execute("layer.newFillLayer.solidColor", json!({})).unwrap();
    same(&s, "a fill layer without a shape");
    let mut cmyk = crate::session();
    cmyk.execute("file.new", json!({"width": 40, "height": 30, "mode": "cmyk"})).unwrap();
    same(&cmyk, "a CMYK document");
    assert!(!cmyk.is_enabled(ID), "a CMYK document");
}

/// A filter layer writes nothing in SVG, so a masked group measures its bounds without it: a Minimum filter that
/// would shrink the group's pixels does not crop the shape the SVG still writes whole. The copy names each filter
/// layer it left out.
#[test]
fn a_groups_filter_layer_is_left_out_of_its_bounds_and_reported() {
    let mut s = document();
    let rect = rectangle(&mut s);
    let group = s
        .edit("group", |doc, _| {
            let at = doc.layers.iter().position(|l| l.id == LayerId(rect)).unwrap();
            let shape = doc.layers.remove(at);
            let minimum = photocraft_doc::FilterLayer { command: "filter.other.minimum".into(), params: json!({"radius": 5.0}) };
            let mut group = Layer::group("Group 1", vec![shape, Layer::new("Shrink", LayerContent::Filter(minimum))]);
            group.mask = Some(LayerMask::reveal_all());
            let id = group.id;
            doc.layers.push(group);
            Ok(id.0)
        })
        .unwrap();
    let r = s.execute(ID, json!({"layer": group})).unwrap();
    let svg = r["svg"].as_str().unwrap();
    assert_eq!(size(svg), (60, 40), "the rectangle's own bounds: {svg}");
    let warnings = r["warnings"].as_array().unwrap();
    assert!(warnings.iter().any(|w| w.as_str().is_some_and(|w| w.contains("Shrink"))), "{r}");
    let plain = s.execute(ID, json!({"layer": rect})).unwrap();
    assert!(plain["warnings"].as_array().unwrap().is_empty(), "a layer without filter layers copies whole: {plain}");
}

/// A shape clipped to a filter layer is written whole, so the bounds of a masked group holding it
/// measure it whole too: without the filter layer it is not clipped to the shape below instead.
#[test]
fn a_shape_clipped_to_a_left_out_filter_layer_is_measured_whole() {
    let mut s = document();
    let base = shape(&mut s, json!({"rect": [20, 20, 10, 10], "fill": "#ff0000"}));
    let over = shape(&mut s, json!({"rect": [18, 20, 14, 10], "fill": "#0000ff"}));
    let group = s
        .edit("group", |doc, _| {
            let mut take = |id: u64| {
                let at = doc.layers.iter().position(|l| l.id == LayerId(id)).unwrap();
                doc.layers.remove(at)
            };
            let (base, mut over) = (take(base), take(over));
            over.clipped = true;
            let blur = photocraft_doc::FilterLayer { command: "filter.blur.gaussianBlur".into(), params: json!({"radius": 1.0}) };
            let mut group = Layer::group("Group 1", vec![base, Layer::new("Blur", LayerContent::Filter(blur)), over]);
            group.mask = Some(LayerMask::reveal_all());
            let id = group.id;
            doc.layers.push(group);
            Ok(id.0)
        })
        .unwrap();
    let svg = copy_layer(&mut s, group);
    assert_eq!(size(&svg), (14, 10), "both shapes, the wider one whole: {svg}");
}

/// #29636: Copy SVG keeps list markers (bullets and numbers) on the first line of each list item,
/// does not repeat them on wrapped lines, and keeps an empty list item's marker.
#[test]
fn list_items_keep_their_markers_in_copied_svg() {
    let mut s = document();
    s.execute("type.create", json!({"x": 20, "y": 60, "text": "Alpha\nBeta", "size": 18, "list": "bullet"})).unwrap();
    let bulleted = copy(&mut s);
    assert!(bulleted.contains(">\u{2022}&#32;Alpha</tspan>"), "first bulleted item: {bulleted}");
    assert!(bulleted.contains(">\u{2022}&#32;Beta</tspan>"), "second bulleted item: {bulleted}");
    assert_well_formed(&bulleted);

    // Numbered items in a narrow box wrap without repeating the number on continuation lines.
    s.execute("type.create", json!({"box": [20, 20, 120, 200], "text": "first second third\nfourth", "size": 18, "list": "numbered"})).unwrap();
    let numbered = copy(&mut s);
    let tspans: Vec<&str> = numbered.split("<tspan").skip(1).filter_map(|t| t.split_once('>')?.1.split("</tspan>").next()).collect();
    assert!(tspans.len() >= 3, "wrapped first item plus second item: {numbered}");
    assert!(tspans[0].starts_with("1.&#32;"), "first line starts with 1.: {tspans:?}");
    assert!(!tspans[1].starts_with("1.") && !tspans[1].starts_with("2."), "wrapped continuation has no marker: {tspans:?}");
    assert!(tspans.last().unwrap().starts_with("2.&#32;fourth"), "second paragraph is numbered 2.: {tspans:?}");
    assert_well_formed(&numbered);

    // An empty list item still emits its marker.
    for (list, marker) in [(json!("bullet"), "\u{2022}"), (json!("numbered"), "1.")] {
        s.execute("type.create", json!({"x": 20, "y": 60, "text": "", "size": 18, "list": list})).unwrap();
        let empty = copy(&mut s);
        assert!(empty.contains(&format!(">{marker}</tspan>")), "empty list item keeps {marker}: {empty}");
        assert_well_formed(&empty);
    }
}

#[test]
fn copied_rtl_list_markers_use_an_rtl_embedding() {
    let mut s = document();
    s.execute("type.create", json!({"x": 20, "y": 60, "text": "שלום", "size": 18, "direction": "rtl", "list": "numbered"})).unwrap();
    let svg = copy(&mut s);
    assert!(svg.contains("\u{202B}1.&#32;שלום\u{202C}"), "RTL marker line: {svg}");
}

#[test]
fn empty_layout_box_text_keeps_each_paragraph_marker() {
    let mut s = document();
    s.execute("type.create", json!({"box": [20, 20, 1, 1], "text": "first\nsecond", "size": 18, "list": "numbered"})).unwrap();
    let svg = copy(&mut s);
    assert!(svg.contains("1.&#32;first"), "first paragraph marker: {svg}");
    assert!(svg.contains("2.&#32;second"), "second paragraph marker: {svg}");
}
