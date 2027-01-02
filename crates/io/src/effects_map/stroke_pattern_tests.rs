//! #14998: a pattern stroke (`FrFX`, `PntT` = `Ptrn`) keeps its angle (`Angl`) through PSD, beside
//! Link with Layer (`Lnkd`), the phase, the pattern reference and scale.

use super::*;

fn stroke(paint: FxPaint, fill: StrokeFill) -> Effect {
    Effect::Stroke(StrokeFx { common: FxCommon::new(BlendMode::Normal, 1.0), size: 20.0, position: StrokePosition::Outside, paint, overprint: false, fill })
}

fn checker() -> FxPaint {
    FxPaint::Pattern { name: "Checker".into(), id: "abc".into(), scale: 1.0 }
}

fn read(d: Descriptor) -> StrokeFx {
    let mut data = 0u32.to_be_bytes().to_vec();
    data.extend(VersionedDescriptor::new(Descriptor::new("null").with("FrFX", Value::Descriptor(d))).to_bytes());
    let (_, back) = parse_lfx2(&data).unwrap();
    let [Effect::Stroke(s)] = back.as_slice() else { panic!("{back:?}") };
    s.clone()
}

fn pattern_stroke(extra: impl FnOnce(Descriptor) -> Descriptor) -> Descriptor {
    let d = Descriptor::new("FrFX")
        .with("enab", Value::Boolean(true))
        .with("PntT", Value::Enumerated { type_id: Id::new("FrFl"), value: Id::new("Ptrn") })
        .with("Ptrn", Value::Descriptor(pattern_ref_desc("Checker", "abc")));
    extra(d)
}

#[test]
fn a_pattern_strokes_angle_link_and_phase_round_trip() {
    for (angle, link, phase) in [(45.0, false, (4.0, 0.0)), (-30.0, true, (100.0, 75.0)), (0.0, true, (0.0, 0.0))] {
        let fill = StrokeFill { angle, link, phase, ..StrokeFill::default() };
        let paint = FxPaint::Pattern { name: "Checker".into(), id: "abc".into(), scale: 0.5 };
        let (_, back) = parse_lfx2(&write_lfx2(false, &[stroke(paint.clone(), fill.clone())])).unwrap();
        let [Effect::Stroke(s)] = back.as_slice() else { panic!("{back:?}") };
        assert_eq!((&s.paint, &s.fill), (&paint, &fill));
    }
}

#[test]
fn the_stroke_writes_its_angle_beside_lnkd() {
    let fill = StrokeFill { angle: 10.0, link: false, phase: (4.0, 2.0), ..StrokeFill::default() };
    let d = effects_descriptor(false, &[stroke(checker(), fill)]);
    let Some(Value::Descriptor(fx)) = d.get("FrFX") else { panic!("FrFX") };
    assert!(matches!(fx.get("Lnkd"), Some(Value::Boolean(false))));
    assert_eq!(num(fx.get("Angl")), Some(10.0));
}

#[test]
fn a_pattern_stroke_without_the_keys_is_linked_at_angle_0_and_phase_0() {
    let s = read(pattern_stroke(|d| d));
    assert_eq!((s.paint, s.fill), (checker(), StrokeFill::default()));
}

#[test]
fn a_pattern_stroke_reads_algn_when_lnkd_is_absent() {
    assert!(!read(pattern_stroke(|d| d.with("Algn", Value::Boolean(false)))).fill.link);
    // `Lnkd` wins when both are there.
    let both = pattern_stroke(|d| d.with("Algn", Value::Boolean(false)).with("Lnkd", Value::Boolean(true)));
    assert!(read(both).fill.link);
}

#[test]
fn malformed_placement_keys_fall_back_without_panicking() {
    let d = pattern_stroke(|d| d.with("Lnkd", Value::Double(1.0)).with("Angl", Value::Text(UnicodeString::new_nul("x"))).with("phase", Value::Boolean(true)));
    assert_eq!(read(d).fill, StrokeFill::default());
    let d = pattern_stroke(|d| d.with("Angl", Value::Double(f64::NAN)));
    assert_eq!(read(d).fill.angle, 0.0);
}

#[test]
fn an_imported_angle_outside_360_is_clamped_as_the_stroke_command_clamps_it() {
    // A saved style or default copies the snapshot's angle into `patternAngle`, which the Stroke
    // command clamps to ±360; clamping at import keeps the live stroke and the preset in step.
    // A finite angle too large for f32 clamps too, rather than overflowing to infinity and reading as 0.
    for (angle, want) in [(400.0, 360.0), (-720.0, -360.0), (360.0, 360.0), (-45.0, -45.0), (1e40, 360.0), (-1e40, -360.0)] {
        let d = pattern_stroke(|d| d.with("Angl", Value::Double(angle)));
        assert_eq!(read(d).fill.angle, want, "Angl {angle}");
    }
}
