//! #31733: SVG open command parameters (`file.openAs`) and ATN `Open` steps with `As: svgFormat`.

use super::*;
use crate::actions_cmds::ActionStep;
use craft_psd::atn::{AtnAction, AtnEvent, AtnFile, AtnItem};
use craft_psd::descriptor::{Descriptor, UnicodeString, Value as D};
use photocraft_doc::LayerContent;
use photocraft_geom::Size;
use serde_json::json;

const TEST_SVG: &[u8] =
    br##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="60" viewBox="0 0 100 60"><rect x="10" y="10" width="80" height="40" fill="#ff0000"/></svg>"##;

const RASTER_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="60" viewBox="0 0 100 60">
<defs><filter id="b"><feGaussianBlur stdDeviation="2"/></filter></defs>
<rect x="10" y="10" width="80" height="40" fill="#00ff00" filter="url(#b)"/>
</svg>"##;

fn rsl(v: f64) -> D {
    D::UnitFloat { unit: *b"#Rsl", value: v }
}

fn pt(v: f64) -> D {
    D::UnitFloat { unit: *b"#Rlt", value: v }
}

fn open_item(d: Descriptor) -> AtnItem {
    AtnItem { event: AtnEvent::Code(*b"Opn "), dictionary: b"Open".to_vec(), descriptor: Some(d), ..Default::default() }
}

fn import_items(items: Vec<AtnItem>) -> Imported {
    let file = AtnFile {
        name: UnicodeString::new_nul("SVG Open"),
        actions: vec![AtnAction { name: UnicodeString::new_nul("Open SVG"), items, ..Default::default() }],
        ..Default::default()
    };
    import(&atn::write(&file).unwrap()).unwrap()
}

fn temp_svg(name: &str, bytes: &[u8]) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("photocraft-svg-open-{}-{}", std::process::id(), name));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("test.svg");
    std::fs::write(&path, bytes).unwrap();
    path
}

#[test]
fn atn_svg_open_constrained_width_and_height_import_play_and_export() {
    let path = temp_svg("constrained", TEST_SVG);
    let path_str = path.to_string_lossy().into_owned();

    let by_width = desc("null").with("null", path_value(&path_str)).with(
        "As  ",
        D::Descriptor(
            desc("svgFormat")
                .with("Wdth", px(150.0))
                .with("Rslt", rsl(144.0))
                .with("Md  ", enm("ClrS", "RGBC"))
                .with("AntA", D::Boolean(true))
                .with("CnsP", D::Boolean(true)),
        ),
    );
    let by_height = desc("null")
        .with("null", path_value(&path_str))
        .with("As  ", D::Descriptor(desc("svgFormat").with("Hght", px(90.0)).with("Rslt", rsl(144.0)).with("CnsP", D::Boolean(true))));
    let both_constrained = desc("null")
        .with("null", path_value(&path_str))
        .with("As  ", D::Descriptor(desc("svgFormat").with("Wdth", px(150.0)).with("Hght", px(200.0)).with("Rslt", rsl(144.0)).with("CnsP", D::Boolean(true))));

    let imported = import_items(vec![open_item(by_width.clone()), open_item(by_height.clone()), open_item(both_constrained.clone())]);
    assert!(imported.unsupported.is_empty(), "{:?}", imported.unsupported);
    assert_eq!(imported.actions[0].steps.len(), 3);

    // Export and re-import round-trips the exact settings.
    let (bytes, skipped) = export("SVG Open", &[&imported.actions[0]], &[], false).unwrap();
    assert!(skipped.is_empty(), "{skipped:?}");
    let reimported = import(&bytes).unwrap();
    assert_eq!(reimported.actions[0].steps, imported.actions[0].steps);

    let parsed_out = atn::parse(&bytes).unwrap();
    assert_eq!(parsed_out.actions[0].items[0].descriptor.as_ref(), Some(&by_width));
    assert_eq!(parsed_out.actions[0].items[1].descriptor.as_ref(), Some(&by_height));
    assert_eq!(parsed_out.actions[0].items[2].descriptor.as_ref(), Some(&both_constrained));

    // Playing each step produces 150 x 90 px at 144 ppi.
    for step in &imported.actions[0].steps {
        let mut s = crate::session();
        s.execute(&step.command, step.params.clone()).unwrap();
        let doc = &s.active().unwrap().doc;
        assert_eq!(doc.size, Size::new(150, 90), "step: {step:?}");
        assert_eq!(doc.resolution_dpi, 144.0, "step: {step:?}");
    }
}

#[test]
fn atn_svg_open_unconstrained_percent_points_and_missing_size() {
    let path = temp_svg("units", TEST_SVG);
    let path_str = path.to_string_lossy().into_owned();

    // Unconstrained (width + height, no CnsP): 150 x 120 px at 72 ppi.
    let unconstrained =
        desc("null").with("null", path_value(&path_str)).with("As  ", D::Descriptor(desc("svgFormat").with("Wdth", px(150.0)).with("Hght", px(120.0))));
    // 50% at 144 ppi -> half of natural (200 x 120) = 100 x 60 px at 144 ppi.
    let half_percent = desc("null")
        .with("null", path_value(&path_str))
        .with("As  ", D::Descriptor(desc("svgFormat").with("Wdth", pct(50.0)).with("Rslt", rsl(144.0)).with("CnsP", D::Boolean(true))));
    // 144 pt (= 2 in) at 144 ppi -> 288 px wide, 173 px tall (288 * 60 / 100 = 172.8 -> 173).
    let two_inches = desc("null")
        .with("null", path_value(&path_str))
        .with("As  ", D::Descriptor(desc("svgFormat").with("Wdth", pt(144.0)).with("Rslt", rsl(144.0)).with("CnsP", D::Boolean(true))));
    // Missing size with resolution 144 -> natural size 200 x 120 px at 144 ppi.
    let res_only = desc("null").with("null", path_value(&path_str)).with("As  ", D::Descriptor(desc("svgFormat").with("Rslt", rsl(144.0))));
    // Pixel width without resolution -> 150 x 90 px at 72 ppi (never double-scaled).
    let px_no_res =
        desc("null").with("null", path_value(&path_str)).with("As  ", D::Descriptor(desc("svgFormat").with("Wdth", px(150.0)).with("CnsP", D::Boolean(true))));

    let cases = [
        (unconstrained, Size::new(150, 120), 72.0_f32),
        (half_percent, Size::new(100, 60), 144.0_f32),
        (two_inches, Size::new(288, 173), 144.0_f32),
        (res_only, Size::new(200, 120), 144.0_f32),
        (px_no_res, Size::new(150, 90), 72.0_f32),
    ];

    let imported = import_items(cases.iter().map(|(d, _, _)| open_item(d.clone())).collect());
    assert!(imported.unsupported.is_empty(), "{:?}", imported.unsupported);

    let (bytes, skipped) = export("SVG Open", &[&imported.actions[0]], &[], false).unwrap();
    assert!(skipped.is_empty(), "{skipped:?}");
    let reimported = import(&bytes).unwrap();
    assert_eq!(reimported.actions[0].steps, imported.actions[0].steps);

    for (step, (_, expected_size, expected_dpi)) in imported.actions[0].steps.iter().zip(cases.iter()) {
        let mut s = crate::session();
        s.execute(&step.command, step.params.clone()).unwrap();
        let doc = &s.active().unwrap().doc;
        assert_eq!(doc.size, *expected_size, "step: {step:?}");
        assert_eq!(doc.resolution_dpi, *expected_dpi, "step: {step:?}");
    }
}

#[test]
fn svg_open_non_uniform_scale_scales_raster_fallback_and_shapes() {
    let path = temp_svg("nonuniform-raster", RASTER_SVG);
    let path_str = path.to_string_lossy().into_owned();

    let mut s = crate::session();
    s.execute("file.openAs", json!({"path": path_str, "width": 200, "height": 240, "constrainProportions": false})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert_eq!(doc.size, Size::new(200, 240));
    assert_eq!(doc.resolution_dpi, 72.0);
    // The filtered rect (10..90, 10..50) scaled by (2.0, 4.0) should span roughly (20..180, 40..200).
    let bounds = match &doc.layers[0].content {
        LayerContent::Raster(surf) => surf.content_bounds(),
        other => panic!("expected raster fallback for filtered rect, got {other:?}"),
    };
    assert!(bounds.width() > 140 && bounds.height() > 140, "expected non-uniformly scaled bounds, got {bounds:?}");
    assert!(bounds.height() > bounds.width(), "y scale (4x) should make height exceed width: {bounds:?}");
}

#[test]
fn svg_open_rejects_invalid_and_unsupported_settings_without_opening() {
    let path = temp_svg("invalid", TEST_SVG);
    let path_str = path.to_string_lossy().into_owned();

    let bad_cases = [
        json!({"path": path_str, "width": 0}),
        json!({"path": path_str, "width": -10}),
        json!({"path": path_str, "height": 0}),
        json!({"path": path_str, "resolution": 0}),
        json!({"path": path_str, "resolution": -72}),
        json!({"path": path_str, "width": 100, "resolution": 0.5}),
        json!({"path": path_str, "units": "pt"}),
        json!({"path": path_str, "units": "percent", "resolution": 144}),
        json!({"path": path_str, "resolution": 50000}),
        json!({"path": path_str, "width": 100000}),
        json!({"path": path_str, "mode": "cmyk"}),
        json!({"path": path_str, "mode": "lab"}),
        json!({"path": path_str, "mode": "grayscale"}),
        json!({"path": path_str, "antiAlias": false}),
        json!({"path": path_str, "width": "800"}),
        json!({"path": path_str, "resolution": "144"}),
        json!({"path": path_str, "mode": 3}),
        json!({"path": path_str, "antiAlias": "yes"}),
        json!({"path": path_str, "units": "cm", "width": 10}),
    ];
    for params in bad_cases {
        let mut s = crate::session();
        let err = s.execute("file.openAs", params.clone()).unwrap_err();
        assert!(!err.to_string().is_empty(), "expected clear error for {params}");
        assert!(s.documents().is_empty(), "must open nothing on error for {params}");
    }
}

#[test]
fn atn_open_other_as_formats_stay_unsupported() {
    let pdf_open = desc("null").with("null", path_value("/in/doc.pdf")).with("As  ", D::Descriptor(desc("genericPDF")));
    let unknown_svg_key = desc("null")
        .with("null", path_value("/in/icon.svg"))
        .with("As  ", D::Descriptor(desc("svgFormat").with("Wdth", px(100.0)).with("unknownSvgKey", D::Boolean(true))));
    let mixed_units =
        desc("null").with("null", path_value("/in/icon.svg")).with("As  ", D::Descriptor(desc("svgFormat").with("Wdth", px(100.0)).with("Hght", pct(50.0))));

    for d in [pdf_open, unknown_svg_key, mixed_units] {
        let imported = import_items(vec![open_item(d.clone())]);
        assert_eq!(imported.actions[0].steps[0].command, PHOTOSHOP_STEP);
        let (again, _) = export("SVG Open", &[&imported.actions[0]], &[], false).unwrap();
        assert_eq!(atn::parse(&again).unwrap().actions[0].items[0].descriptor.as_ref(), Some(&d));
    }
}

#[test]
fn open_as_raw_keeps_width_and_height_meaning() {
    let dir = std::env::temp_dir().join(format!("photocraft-raw-open-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("sample.raw");
    // 4 x 3 single-channel 8-bit Photoshop Raw = 12 bytes.
    std::fs::write(&path, vec![128_u8; 12]).unwrap();
    let mut s = crate::session();
    s.execute("file.openAs", json!({"path": path.to_string_lossy(), "as": "raw", "width": 4, "height": 3})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert_eq!(doc.size, Size::new(4, 3));
}

#[test]
fn atn_svg_open_unsupported_mode_or_antialias_roundtrips_and_fails_on_play() {
    let path = temp_svg("unsupported-atn", TEST_SVG);
    let path_str = path.to_string_lossy().into_owned();

    let cmyk_step = desc("null")
        .with("null", path_value(&path_str))
        .with("As  ", D::Descriptor(desc("svgFormat").with("Wdth", px(150.0)).with("Md  ", enm("ClrS", "CMYC")).with("AntA", D::Boolean(false))));
    let imported = import_items(vec![open_item(cmyk_step.clone())]);
    assert!(imported.unsupported.is_empty());
    assert_eq!(
        imported.actions[0].steps[0],
        ActionStep::new("file.openAs", json!({"path": path_str, "as": "svg", "width": 150, "mode": "cmyk", "antiAlias": false}))
    );

    let (bytes, skipped) = export("SVG Open", &[&imported.actions[0]], &[], false).unwrap();
    assert!(skipped.is_empty());
    assert_eq!(atn::parse(&bytes).unwrap().actions[0].items[0].descriptor.as_ref(), Some(&cmyk_step));

    let mut s = crate::session();
    assert!(s.execute(&imported.actions[0].steps[0].command, imported.actions[0].steps[0].params.clone()).is_err());
    assert!(s.documents().is_empty());
}

#[test]
fn svg_open_without_params_matches_default_and_rejects_svg_params_on_png() {
    let path = temp_svg("default", TEST_SVG);
    let path_str = path.to_string_lossy().into_owned();
    let mut s = crate::session();
    s.execute("file.openAs", json!({"path": path_str})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert_eq!(doc.size, Size::new(100, 60));
    assert_eq!(doc.resolution_dpi, 72.0);

    // SVG open options on a non-SVG file change nothing: the file opens as it would without them, and the result says so.
    let dir = std::env::temp_dir().join(format!("photocraft-png-svg-opts-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let png_path = dir.join("tiny.png");
    let png_doc = photocraft_doc::Document::new("tiny", Size::new(2, 2), photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8);
    let png_bytes = photocraft_io::export_flat(&png_doc, photocraft_codecs::Format::Png, &photocraft_io::ExportOptions::default()).unwrap().bytes;
    std::fs::write(&png_path, png_bytes).unwrap();
    let mut s2 = crate::session();
    let opened = s2.execute("file.openAs", json!({"path": png_path.to_string_lossy(), "resolution": 144, "width": 800})).unwrap();
    assert_eq!(s2.documents().len(), 1);
    assert_eq!(s2.active().unwrap().doc.size, Size::new(2, 2));
    let warnings = opened["warnings"].as_array().unwrap();
    assert!(warnings.iter().any(|w| w.as_str().is_some_and(|w| w.contains("SVG open settings were ignored") && w.contains("tiny.png"))), "{warnings:?}");
}

#[test]
fn svg_open_values_invalid_for_svg_are_ignored_for_other_files() {
    let dir = std::env::temp_dir().join(format!("photocraft-png-bad-svg-opts-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let png_path = dir.join("tiny.png");
    let png_doc = photocraft_doc::Document::new("tiny", Size::new(2, 2), photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8);
    let png_bytes = photocraft_io::export_flat(&png_doc, photocraft_codecs::Format::Png, &photocraft_io::ExportOptions::default()).unwrap().bytes;
    std::fs::write(&png_path, png_bytes).unwrap();
    let png = png_path.to_string_lossy().into_owned();
    for extra in [
        json!({"mode": "grayscale"}),
        json!({"antiAlias": false}),
        json!({"width": 0}),
        json!({"resolution": 50000}),
        json!({"width": "800"}),
        json!({"height": true}),
        json!({"resolution": "144"}),
        json!({"mode": 3}),
        json!({"mode": "sepia"}),
        json!({"antiAlias": "yes"}),
        json!({"constrainProportions": 1}),
        json!({"units": "cm", "width": 10}),
        json!({"units": "pt"}),
    ] {
        let mut params = json!({"path": png});
        params.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let mut s = crate::session();
        let opened = s.execute("file.openAs", params.clone()).unwrap();
        assert_eq!(s.active().unwrap().doc.size, Size::new(2, 2), "{params}");
        let warnings = opened["warnings"].as_array().unwrap();
        assert!(warnings.iter().any(|w| w.as_str().is_some_and(|w| w.contains("SVG open settings were ignored"))), "{params}: {warnings:?}");
    }
}

#[test]
fn svg_open_unconstrained_side_not_given_is_limited_not_refused() {
    let ultra_wide = temp_svg(
        "ultra-wide-unconstrained",
        br##"<svg xmlns="http://www.w3.org/2000/svg" width="40000" height="1"><rect width="40000" height="1" fill="#ff0000"/></svg>"##,
    );
    let mut s = crate::session();
    let opened = s.execute("file.openAs", json!({"path": ultra_wide.to_string_lossy(), "height": 5, "constrainProportions": false})).unwrap();
    assert_eq!(s.active().unwrap().doc.size, Size::new(16384, 5));
    let warnings = opened["warnings"].as_array().unwrap();
    assert!(warnings.iter().any(|w| w.as_str().is_some_and(|w| w.contains("limited to"))), "{warnings:?}");
    // A width asked for above the limit is still refused.
    let mut s = crate::session();
    assert!(s.execute("file.openAs", json!({"path": ultra_wide.to_string_lossy(), "width": 20000, "height": 5, "constrainProportions": false})).is_err());
    assert!(s.documents().is_empty());
}

#[test]
fn atn_svg_open_partial_mode_or_antialias_without_size_or_res_stays_photoshop_step() {
    let mode_only = desc("null").with("null", path_value("/in/icon.svg")).with("As  ", D::Descriptor(desc("svgFormat").with("Md  ", enm("ClrS", "RGBC"))));
    let antialias_only = desc("null").with("null", path_value("/in/icon.svg")).with("As  ", D::Descriptor(desc("svgFormat").with("AntA", D::Boolean(true))));
    let mode_and_antialias = desc("null")
        .with("null", path_value("/in/icon.svg"))
        .with("As  ", D::Descriptor(desc("svgFormat").with("Md  ", enm("ClrS", "RGBC")).with("AntA", D::Boolean(true))));
    let mode_and_constrain = desc("null")
        .with("null", path_value("/in/icon.svg"))
        .with("As  ", D::Descriptor(desc("svgFormat").with("Md  ", enm("ClrS", "RGBC")).with("CnsP", D::Boolean(true))));

    for d in [mode_only, antialias_only, mode_and_antialias, mode_and_constrain] {
        let imported = import_items(vec![open_item(d.clone())]);
        assert_eq!(imported.actions[0].steps[0].command, PHOTOSHOP_STEP, "descriptor should stay photoshopStep: {d:?}");
        let (again, _) = export("SVG Open", &[&imported.actions[0]], &[], false).unwrap();
        assert_eq!(atn::parse(&again).unwrap().actions[0].items[0].descriptor.as_ref(), Some(&d));
    }
}

#[test]
fn atn_svg_open_export_skips_mode_or_antialias_without_size_or_resolution() {
    let action = crate::actions_cmds::Action::new(
        "Open SVG",
        vec![
            ActionStep::new("file.openAs", json!({"path": "/in/icon.svg", "as": "svg", "mode": "rgb"})),
            ActionStep::new("file.openAs", json!({"path": "/in/icon.svg", "as": "svg", "antiAlias": true, "constrainProportions": true})),
            ActionStep::new("file.openAs", json!({"path": "/in/icon.svg", "as": "svg", "antiAlias": true, "resolution": 144})),
        ],
    );
    assert!(export("SVG Open", &[&action], &[], false).is_err());
    let (bytes, skipped) = export("SVG Open", &[&action], &[], true).unwrap();
    assert_eq!(skipped.len(), 2, "{skipped:?}");
    assert_eq!(atn::parse(&bytes).unwrap().actions[0].items.len(), 1);
}

#[test]
fn atn_svg_open_export_accepts_svgz_selector() {
    let action = crate::actions_cmds::Action::new(
        "Open SVGZ",
        vec![
            ActionStep::new("file.openAs", json!({"path": "/in/icon.svgz", "as": "svgz", "width": 150})),
            ActionStep::new("file.openAs", json!({"path": "/in/icon.svgz", "as": ".SVGZ"})),
        ],
    );
    let (bytes, skipped) = export("SVGZ Open", &[&action], &[], false).unwrap();
    assert!(skipped.is_empty(), "svgz steps should export without skipping: {skipped:?}");
    let parsed = atn::parse(&bytes).unwrap();
    assert_eq!(
        parsed.actions[0].items[0].descriptor.as_ref(),
        Some(&desc("null").with("null", path_value("/in/icon.svgz")).with("As  ", D::Descriptor(desc("svgFormat").with("Wdth", px(150.0)))))
    );
    assert_eq!(
        parsed.actions[0].items[1].descriptor.as_ref(),
        Some(&desc("null").with("null", path_value("/in/icon.svgz")).with("As  ", D::Descriptor(desc("svgFormat"))))
    );
}

#[test]
fn svg_open_rejects_underflowing_f32_resolution() {
    let path = temp_svg("underflow-res", TEST_SVG);
    let path_str = path.to_string_lossy().into_owned();
    let mut s = crate::session();
    let err = s.execute("file.openAs", json!({"path": path_str, "width": 100, "resolution": 1e-50})).unwrap_err();
    assert!(!err.to_string().is_empty());
    assert!(s.documents().is_empty());
}

#[test]
fn svg_open_rejects_enlarged_whole_tree_fallback_over_raster_limit() {
    let mut svg = String::from(r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="60" viewBox="0 0 100 60">"##);
    for i in 0..2001 {
        let x = i % 100;
        let y = (i / 100) % 60;
        svg.push_str(&format!(r##"<rect x="{x}" y="{y}" width="1" height="1" fill="#ff0000"/>"##));
    }
    svg.push_str("</svg>");
    let path = temp_svg("over-raster-fallback", svg.as_bytes());
    let path_str = path.to_string_lossy().into_owned();

    let mut s = crate::session();
    let err = s.execute("file.openAs", json!({"path": path_str, "width": 7000})).unwrap_err();
    assert!(err.to_string().contains("24000000") || err.to_string().contains("limit"), "unexpected error: {err}");
    assert!(s.documents().is_empty(), "must not open an empty document on whole-tree raster limit overflow");
}

#[test]
fn svg_open_settings_that_size_nothing_keep_the_default_fit_and_minimum_side() {
    let wide = temp_svg(
        "wide-default",
        br##"<svg xmlns="http://www.w3.org/2000/svg" width="20000" height="100"><rect width="20000" height="100" fill="#ff0000"/></svg>"##,
    );
    let mut plain = crate::session();
    plain.execute("file.openAs", json!({"path": wide.to_string_lossy()})).unwrap();
    let mut with_setting = crate::session();
    let opened = with_setting.execute("file.openAs", json!({"path": wide.to_string_lossy(), "antiAlias": true})).unwrap();
    assert_eq!(with_setting.active().unwrap().doc.size, plain.active().unwrap().doc.size);
    let warnings = opened["warnings"].as_array().unwrap();
    assert!(warnings.iter().any(|w| w.as_str().is_some_and(|w| w.contains("scaled down"))), "{warnings:?}");

    // A side the aspect ratio derives is at least one pixel, as in the default open; a size asked for is still checked.
    let thin = temp_svg(
        "thin-constrained",
        br##"<svg xmlns="http://www.w3.org/2000/svg" width="1000" height="1"><rect width="1000" height="1" fill="#ff0000"/></svg>"##,
    );
    let mut s = crate::session();
    s.execute("file.openAs", json!({"path": thin.to_string_lossy(), "width": 10})).unwrap();
    assert_eq!(s.active().unwrap().doc.size, Size::new(10, 1));
    let mut s = crate::session();
    assert!(s.execute("file.openAs", json!({"path": thin.to_string_lossy(), "width": 0.2})).is_err());
    assert!(s.documents().is_empty());

    // An extreme-aspect unsized drawing fitted to MAX_SIDE keeps a 1 px minimum side, matching plain open.
    let ultra_wide = temp_svg(
        "ultra-wide-default",
        br##"<svg xmlns="http://www.w3.org/2000/svg" width="40000" height="1"><rect width="40000" height="1" fill="#ff0000"/></svg>"##,
    );
    let mut plain_wide = crate::session();
    plain_wide.execute("file.openAs", json!({"path": ultra_wide.to_string_lossy()})).unwrap();
    let mut with_setting_wide = crate::session();
    let opened_wide = with_setting_wide.execute("file.openAs", json!({"path": ultra_wide.to_string_lossy(), "antiAlias": true})).unwrap();
    assert_eq!(with_setting_wide.active().unwrap().doc.size, Size::new(16384, 1));
    assert_eq!(with_setting_wide.active().unwrap().doc.size, plain_wide.active().unwrap().doc.size);
    let warnings = opened_wide["warnings"].as_array().unwrap();
    assert!(warnings.iter().any(|w| w.as_str().is_some_and(|w| w.contains("scaled down"))), "{warnings:?}");
}

#[test]
fn atn_svg_open_export_refuses_steps_without_explicit_svg_selector() {
    let action = crate::actions_cmds::Action::new(
        "Auto Detect Open",
        vec![
            ActionStep::new("file.openAs", json!({"path": "/in/tiny.png", "width": 800, "resolution": 144})),
            ActionStep::new("file.openAs", json!({"path": "/in/icon.svg", "width": 150})),
            ActionStep::new("file.openAs", json!({"path": "/in/icon.svg", "as": "svg", "width": 150})),
        ],
    );
    assert!(export("Auto Detect Open", &[&action], &[], false).is_err());
    let (bytes, skipped) = export("Auto Detect Open", &[&action], &[], true).unwrap();
    assert_eq!(skipped.len(), 2, "{skipped:?}");
    assert_eq!(atn::parse(&bytes).unwrap().actions[0].items.len(), 1);
}
