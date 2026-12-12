//! #14998: a pattern stroke (`FrFX`, `PntT` = `Ptrn`) keeps its angle (`Angl`), Link with Layer
//! (`Lnkd`) and phase (`phase`) through PSD, beside the pattern reference and scale.

use super::*;

fn stroke(paint: FxPaint) -> Effect {
    Effect::Stroke(StrokeFx { common: FxCommon::new(BlendMode::Normal, 1.0), size: 20.0, position: StrokePosition::Outside, paint, overprint: false })
}

fn read(d: Descriptor) -> FxPaint {
    let mut data = 0u32.to_be_bytes().to_vec();
    data.extend(VersionedDescriptor::new(Descriptor::new("null").with("FrFX", Value::Descriptor(d))).to_bytes());
    let (_, back) = parse_lfx2(&data).unwrap();
    let [Effect::Stroke(s)] = back.as_slice() else { panic!("{back:?}") };
    s.paint.clone()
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
        let paint = FxPaint::Pattern { name: "Checker".into(), id: "abc".into(), scale: 0.5, angle, link, phase };
        let (_, back) = parse_lfx2(&write_lfx2(false, &[stroke(paint.clone())])).unwrap();
        let [Effect::Stroke(s)] = back.as_slice() else { panic!("{back:?}") };
        assert_eq!(s.paint, paint);
    }
}

#[test]
fn the_stroke_writes_link_with_layer_as_lnkd() {
    let paint = FxPaint::Pattern { name: "Checker".into(), id: "abc".into(), scale: 1.0, angle: 10.0, link: false, phase: (4.0, 2.0) };
    let d = effects_descriptor(false, &[stroke(paint)]);
    let Some(Value::Descriptor(fx)) = d.get("FrFX") else { panic!("FrFX") };
    assert!(matches!(fx.get("Lnkd"), Some(Value::Boolean(false))));
    assert!(fx.get("Angl").is_some() && get_desc(fx, "phase").is_some());
}

#[test]
fn a_pattern_stroke_without_the_keys_is_linked_at_angle_0_and_phase_0() {
    assert_eq!(read(pattern_stroke(|d| d)), FxPaint::pattern("Checker", "abc", 1.0));
}

#[test]
fn a_pattern_stroke_reads_algn_when_lnkd_is_absent() {
    assert!(matches!(read(pattern_stroke(|d| d.with("Algn", Value::Boolean(false)))), FxPaint::Pattern { link: false, .. }));
    // `Lnkd` wins when both are there.
    let both = pattern_stroke(|d| d.with("Algn", Value::Boolean(false)).with("Lnkd", Value::Boolean(true)));
    assert!(matches!(read(both), FxPaint::Pattern { link: true, .. }));
}

#[test]
fn malformed_placement_keys_fall_back_without_panicking() {
    let d = pattern_stroke(|d| d.with("Lnkd", Value::Double(1.0)).with("Angl", Value::Text(UnicodeString::new_nul("x"))).with("phase", Value::Boolean(true)));
    assert_eq!(read(d), FxPaint::pattern("Checker", "abc", 1.0));
}
