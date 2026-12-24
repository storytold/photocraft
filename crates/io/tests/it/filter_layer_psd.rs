//! PSD has no filter layer (#11408): a PSD save leaves each filter layer out, names it in a
//! warning, and still writes every other layer.

use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{Document, FilterLayer, Layer, LayerContent};
use photocraft_geom::Size;
use photocraft_io::*;

fn names(layers: &[Layer], out: &mut Vec<String>) {
    for l in layers {
        out.push(l.name.clone());
        if let Some(children) = l.children() {
            names(children, out);
        }
    }
}

#[test]
fn psd_export_leaves_filter_layers_out_and_warns() {
    let mut d = Document::new("filters", Size::new(8, 8), ColorMode::Rgb, SampleType::U8);
    let mut pixels = Layer::raster("Pixels", d.pixel_format());
    pixels.surface_mut().unwrap().write_pixel(1, 1, &[1.0, 0.0, 0.0, 1.0]);
    let blur = FilterLayer { command: "filter.blur.gaussianBlur".into(), params: serde_json::json!({"radius": 2.0}) };
    d.layers.push(pixels);
    d.layers.push(Layer::group("Group", vec![Layer::new("Soft Focus", LayerContent::Filter(blur))]));
    for (path, opts) in [("x.psd", ExportOptions::default()), ("x.psb", ExportOptions { force_psb: true, ..Default::default() })] {
        let r = export(&d, path, &opts).expect("export");
        assert_eq!(r.warnings.iter().filter(|w| w.contains("Soft Focus")).count(), 1, "{path}: {:?}", r.warnings);
        let imported = import(path, &r.bytes).expect("import");
        let mut found = Vec::new();
        names(&imported.document.layers, &mut found);
        assert!(found.iter().any(|n| n == "Pixels") && found.iter().any(|n| n == "Group"), "{path}: {found:?}");
        assert!(!found.iter().any(|n| n == "Soft Focus"), "{path}: {found:?}");
    }
}

/// The layers clipped to a filter layer are saved unclipped: left clipped, they would clip to the
/// layer beneath the filter layer instead. A layer clipped to a pixel layer stays clipped.
#[test]
fn psd_export_releases_the_layers_clipped_to_a_filter_layer() {
    let mut d = Document::new("filters", Size::new(8, 8), ColorMode::Rgb, SampleType::U8);
    let mut base = Layer::raster("Base", d.pixel_format());
    base.surface_mut().unwrap().write_pixel(1, 1, &[1.0, 0.0, 0.0, 1.0]);
    let mut on_base = Layer::raster("On Base", d.pixel_format());
    on_base.clipped = true;
    let blur = FilterLayer { command: "filter.blur.gaussianBlur".into(), params: serde_json::json!({"radius": 2.0}) };
    let mut on_filter = Layer::raster("On Filter", d.pixel_format());
    on_filter.clipped = true;
    d.layers.extend([base, on_base, Layer::new("Soft Focus", LayerContent::Filter(blur)), on_filter]);
    let r = export(&d, "x.psd", &ExportOptions::default()).expect("export");
    assert!(r.warnings.iter().any(|w| w.contains("On Filter")), "{:?}", r.warnings);
    let imported = import("x.psd", &r.bytes).expect("import");
    let clipped = |name: &str| imported.document.layers.iter().find(|l| l.name == name).map(|l| l.clipped);
    assert_eq!(clipped("On Base"), Some(true));
    assert_eq!(clipped("On Filter"), Some(false));
}

/// A clipped filter layer left out keeps the run it sits in: a layer clipped above both an omitted
/// filter layer and a filter layer clipped to it still had the omitted filter as its base, so it is
/// saved unclipped, not clipped to the pixel layer beneath them.
#[test]
fn psd_export_keeps_a_release_through_a_clipped_filter_layer() {
    let mut d = Document::new("filters", Size::new(8, 8), ColorMode::Rgb, SampleType::U8);
    let mut base = Layer::raster("Base", d.pixel_format());
    base.surface_mut().unwrap().write_pixel(1, 1, &[1.0, 0.0, 0.0, 1.0]);
    let filter = |name: &str| {
        Layer::new(name, LayerContent::Filter(FilterLayer { command: "filter.blur.gaussianBlur".into(), params: serde_json::json!({"radius": 2.0}) }))
    };
    let mut clipped_filter = filter("Clipped Blur");
    clipped_filter.clipped = true;
    let mut on_filter = Layer::raster("On Filter", d.pixel_format());
    on_filter.clipped = true;
    d.layers.extend([base, filter("Soft Focus"), clipped_filter, on_filter]);
    let r = export(&d, "x.psd", &ExportOptions::default()).expect("export");
    let imported = import("x.psd", &r.bytes).expect("import");
    let on = imported.document.layers.iter().find(|l| l.name == "On Filter").map(|l| l.clipped);
    assert_eq!(on, Some(false), "{:?}", r.warnings);
}

/// Link Layers stores one group id per saved record, by position: a filter layer left out has no
/// entry, so the linked layers around it keep their links, in a group too.
#[test]
fn psd_export_keeps_links_around_a_filter_layer() {
    let mut d = Document::new("filters", Size::new(8, 8), ColorMode::Rgb, SampleType::U8);
    let filter = || {
        Layer::new("Soft Focus", LayerContent::Filter(FilterLayer { command: "filter.blur.gaussianBlur".into(), params: serde_json::json!({"radius": 2.0}) }))
    };
    let linked = |name: &str, group: u64| {
        let mut l = Layer::raster(name, d.pixel_format());
        l.surface_mut().unwrap().write_pixel(1, 1, &[1.0, 0.0, 0.0, 1.0]);
        l.link_group = Some(group);
        l
    };
    let (a, b, c, e) = (linked("A", 1), linked("B", 1), linked("C", 2), linked("E", 2));
    d.layers.extend([a, filter(), b, Layer::group("Group", vec![c, filter(), e])]);
    let r = export(&d, "x.psd", &ExportOptions::default()).expect("export");
    let imported = import("x.psd", &r.bytes).expect("import");
    let mut links = Vec::new();
    fn walk(layers: &[Layer], out: &mut Vec<(String, Option<u64>)>) {
        for l in layers {
            out.push((l.name.clone(), l.link_group));
            if let Some(children) = l.children() {
                walk(children, out);
            }
        }
    }
    walk(&imported.document.layers, &mut links);
    let link = |name: &str| links.iter().find(|(n, _)| n == name).and_then(|(_, g)| *g);
    assert!(link("A").is_some() && link("A") == link("B"), "{links:?}");
    assert!(link("C").is_some() && link("C") == link("E") && link("C") != link("A"), "{links:?}");
    assert_eq!(link("Group"), None, "{links:?}");
}
