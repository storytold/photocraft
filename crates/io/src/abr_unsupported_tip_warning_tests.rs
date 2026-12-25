use super::*;
use craft_psd::abr::write_v6;
use craft_psd::descriptor::UnicodeString;

fn text_val(s: &str) -> Value {
    Value::Text(UnicodeString::new_nul(s))
}

fn px(v: f64) -> Value {
    Value::UnitFloat { unit: *b"#Pxl", value: v }
}

fn pct_val(v: f64) -> Value {
    Value::UnitFloat { unit: *b"#Prc", value: v }
}

fn preset_with_tip(name: &str, tip: Descriptor) -> Descriptor {
    Descriptor::new("brushPreset").with("Nm  ", text_val(name)).with("Brsh", Value::Descriptor(tip))
}

fn computed_tip(diameter: f64) -> Descriptor {
    Descriptor::new("computedBrush").with("Dmtr", px(diameter)).with("Hrdn", pct_val(100.0)).with("Spcn", pct_val(25.0))
}

fn sampled_tip(id: &str) -> Descriptor {
    Descriptor::new("sampledBrush").with("Dmtr", px(16.0)).with("Spcn", pct_val(25.0)).with("sampledData", text_val(id))
}

fn bristle_tip(diameter: f64) -> Descriptor {
    Descriptor::new("dBrush")
        .with("Shp ", Value::Integer(0))
        .with("Dmtr", px(diameter))
        .with("Dnst", pct_val(31.0))
        .with("Lngt", pct_val(137.0))
        .with("thickness", pct_val(1.0))
        .with("stiffness", pct_val(85.0))
        .with("Spcn", pct_val(2.0))
}

fn erodible_tip(diameter: f64) -> Descriptor {
    Descriptor::new("dTips")
        .with("Dmtr", px(diameter))
        .with("dtipsType", Value::Integer(0))
        .with("Shp ", Value::Integer(3))
        .with("dtipsHardness", pct_val(48.0))
        .with("dtipsGridSize", Value::Integer(5))
        .with("dtipsErodibleTipHeightMap", Value::RawData(vec![0; 16]))
        .with("dtipsAirbrushCutoffAngle", Value::Integer(15))
        .with("Spcn", pct_val(2.0))
}

fn airbrush_tip(diameter: f64) -> Descriptor {
    Descriptor::new("dTips")
        .with("Dmtr", px(diameter))
        .with("dtipsType", Value::Integer(1))
        .with("dtipsHardness", pct_val(100.0))
        .with("dtipsAirbrushCutoffAngle", Value::Integer(1))
        .with("dtipsAirbrushGranularity", pct_val(20.0))
        .with("dtipsAirbrushSplatSize", pct_val(10.0))
        .with("dtipsAirbrushSplatCount", Value::Integer(200))
        .with("Spcn", pct_val(1.0))
}

fn sample(id: &str) -> AbrSample {
    AbrSample { id: id.into(), width: 4, height: 4, depth: 8, data: vec![255; 16] }
}

#[test]
fn erodible_presets_are_skipped_with_a_named_warning() {
    let presets = vec![
        preset_with_tip("Basic Round", computed_tip(19.0)),
        preset_with_tip("Round Point Stiff", bristle_tip(25.0)),
        preset_with_tip("Square Charcoal", erodible_tip(25.0)),
        preset_with_tip("Leaf Stamp", sampled_tip("$leaf")),
        preset_with_tip("Flat Blunt Short Stiff", bristle_tip(36.0)),
        preset_with_tip("Watercolor Wash", airbrush_tip(71.0)),
    ];
    let bytes = write_v6(2, &[sample("$leaf")], &[], &presets, true).unwrap();
    let imported = read_abr(&bytes, "Legacy").unwrap();

    let names: Vec<&str> = imported.presets.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["Basic Round", "Round Point Stiff", "Leaf Stamp", "Flat Blunt Short Stiff", "Watercolor Wash"], "only supported tips import");

    assert!(!imported.warnings.iter().any(|w| w.contains("bristle") || w.contains("airbrush")), "{:?}", imported.warnings);
    let erodible = imported.warnings.iter().find(|w| w.contains("erodible")).expect("erodible warning");
    assert!(erodible.contains("1") && erodible.contains("Square Charcoal") && erodible.contains("not supported"), "{erodible}");
}

/// #28359: a bristle preset keeps its values, given as percentages or as the fractions our export writes.
#[test]
fn a_bristle_preset_keeps_its_values_through_import_and_export() {
    use photocraft_paint::{BristleShape, BristleTip};
    let tip = bristle_tip(400.0).with("Shp ", Value::Integer(9)).with("Angl", Value::UnitFloat { unit: *b"#Ang", value: -30.0 });
    let bytes = write_v6(2, &[], &[], &[preset_with_tip("Wide Fan", tip)], true).unwrap();
    let imported = read_abr(&bytes, "Bristles").unwrap();
    assert!(imported.warnings.is_empty(), "{:?}", imported.warnings);
    let mut file = export::AbrWriter::default();
    file.add(&imported.presets[0], Vec::new()).unwrap();
    let again = read_abr(&file.finish().unwrap().bytes, "Bristles").unwrap();
    for read in [&imported, &again] {
        let b = &read.presets[0].brush;
        let want = BristleTip { shape: BristleShape::FlatFan, density: 0.31, length: 1.37, thickness: 0.01, stiffness: 0.85 };
        assert_eq!(b.tip.bristles(), Some(&want));
        assert_eq!((b.size, b.angle, b.spacing), (300.0, -30.0, 0.02), "the size is the largest the tip takes");
    }
}

/// #28361: an airbrush preset keeps its values through import and export; Distortion is stored as an angle of 1 to 45 degrees.
#[test]
fn an_airbrush_preset_keeps_its_values_through_import_and_export() {
    use photocraft_paint::AirbrushTip;
    let mut tip = Descriptor::new("dTips").with("dtipsAirbrushCutoffAngle", Value::Integer(23)).with("dtipsHardness", pct_val(40.0));
    tip.items.extend(airbrush_tip(400.0).items.into_iter().filter(|(k, _)| !k.is("dtipsAirbrushCutoffAngle") && !k.is("dtipsHardness")));
    let bytes = write_v6(2, &[], &[], &[preset_with_tip("Watercolor Wash", tip)], true).unwrap();
    let imported = read_abr(&bytes, "Sprays").unwrap();
    assert!(imported.warnings.is_empty(), "{:?}", imported.warnings);
    let mut file = export::AbrWriter::default();
    file.add(&imported.presets[0], Vec::new()).unwrap();
    let again = read_abr(&file.finish().unwrap().bytes, "Sprays").unwrap();
    for read in [&imported, &again] {
        let b = &read.presets[0].brush;
        let want = AirbrushTip { distortion: 0.5, granularity: 0.2, spatter_size: 0.1, spatter_amount: 200.0 };
        assert_eq!(b.tip.airbrush(), Some(&want));
        assert_eq!((b.size, b.hardness, b.spacing), (300.0, 0.4, 0.01), "the size is the largest the tip takes");
    }
}

#[test]
fn computed_round_and_sampled_presets_import_without_new_warnings() {
    let presets = vec![preset_with_tip("Basic Round", computed_tip(19.0)), preset_with_tip("Leaf Stamp", sampled_tip("$leaf"))];
    let bytes = write_v6(2, &[sample("$leaf")], &[], &presets, true).unwrap();
    let imported = read_abr(&bytes, "Clean").unwrap();

    let names: Vec<&str> = imported.presets.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["Basic Round", "Leaf Stamp"]);
    assert!(matches!(&*imported.presets[0].brush.tip, TipShape::Round));
    assert!(matches!(&*imported.presets[1].brush.tip, TipShape::Sampled(_)));
    assert!(imported.warnings.is_empty(), "unexpected warnings: {:?}", imported.warnings);
}

#[test]
fn dtips_without_dtips_type_infers_erodible_or_airbrush_from_keys() {
    let erodible = Descriptor::new("dTips").with("Dmtr", px(12.0)).with("dtipsErodibleTipCustomized", Value::Boolean(true));
    let airbrush = Descriptor::new("dTips").with("Dmtr", px(40.0)).with("dtipsAirbrushSplatCount", Value::Integer(50));
    let file = AbrFile { version: 6, presets: vec![preset_with_tip("Worn Pencil", erodible), preset_with_tip("Soft Spray", airbrush)], ..Default::default() };
    let imported = map_file(&file, "Inferred");

    let names: Vec<&str> = imported.presets.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["Soft Spray"], "the unsupported tip does not fall back to round");
    assert_eq!(imported.presets[0].brush.tip.airbrush().map(|t| t.spatter_amount), Some(50.0));
    assert!(imported.warnings.iter().any(|w| w.contains("erodible") && w.contains("Worn Pencil")), "{:?}", imported.warnings);
}

#[test]
fn all_unsupported_file_imports_nothing_and_warns() {
    let bytes = write_v6(2, &[], &[], &[preset_with_tip("Square Charcoal", erodible_tip(42.0))], true).unwrap();
    let imported = read_abr(&bytes, "ErodibleOnly").unwrap();

    assert!(imported.presets.is_empty());
    assert_eq!(imported.warnings.len(), 1, "{:?}", imported.warnings);
    assert!(
        imported.warnings[0].contains("erodible") && imported.warnings[0].contains("1") && imported.warnings[0].contains("Square Charcoal"),
        "{:?}",
        imported.warnings
    );
}
