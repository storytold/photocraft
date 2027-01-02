use super::*;

fn shear(params: J) -> SmartFilter {
    SmartFilter { command: "filter.distort.shear".into(), params, blend: BlendMode::Normal, opacity: 1.0, visible: true }
}

fn point(h: f64, v: f64) -> Value {
    Value::Descriptor(Descriptor::new("Pnt ").with("Hrzn", Value::Double(h)).with("Vrtc", Value::Double(v)))
}

fn measured() -> Descriptor {
    Descriptor::new("Shr ")
        .with("ShrP", Value::List(vec![point(-64.0, 1.0), point(32.0, 62.0), point(63.0, 128.0)]))
        .with("UndA", enumv("UndA", "RptE"))
        .with("ShrS", Value::Integer(0))
        .with("ShrE", Value::Integer(2))
}

fn entry(settings: Descriptor) -> Descriptor {
    Descriptor::new("filterFX")
        .with("Nm  ", Value::Text(UnicodeString::new_nul("Shear...")))
        .with("blendOptions", blend_options(&shear(json!({}))))
        .with("enab", Value::Boolean(true))
        .with("Fltr", Value::Descriptor(settings))
        .with("filterID", Value::Integer(1399353888))
}

#[test]
fn measured_grid_is_an_editable_curve() {
    let f = filter_from_item(&entry(measured()));
    assert_eq!(f, shear(json!({"points": [[0.0, -1.0], [61.0/127.0, 0.5], [1.0, 63.0/64.0]], "undefinedAreas": "repeat"})));
    let item = item_for_filter(&f).unwrap();
    assert_eq!(get_desc(&item, "Fltr"), Some(&measured()));
    assert_eq!(int(&item, "filterID"), Some(1399353888));
    assert_eq!(text_of(&item, "Nm  ").as_deref(), Some("Shear..."));
}

#[test]
fn placed_layer_keeps_the_effective_curve_including_an_amount() {
    let flat = shear(json!({"points": [[0.0, 0.0], [1.0, 0.0]], "undefinedAreas": "wrap"}));
    let stack = FilterStack { filters: vec![flat.clone(), shear(json!({"amount": 40, "undefinedAreas": "repeat"}))], ..Default::default() };
    let mut warnings = Vec::new();
    let spec = PlacedSpec {
        idnt: "shear",
        placed: "shear",
        transform: Affine::IDENTITY,
        perspective: None,
        size: (40.0, 80.0),
        dpi: 72.0,
        warp: None,
        filter_fx: Some(filter_fx(&stack, "Curves", &mut warnings)),
    };
    let bytes = sold_bytes(None, &spec, &mut warnings);
    assert!(warnings.is_empty(), "{warnings:?}");
    let back = parse_sold(&bytes).unwrap().stack.unwrap();
    assert_eq!(back.filters, [flat, shear(json!({"points": [[0.0,0.0],[0.5, f64::from(0.4_f32)],[1.0,0.0]], "undefinedAreas":"repeat"}))]);
}

#[test]
fn incomplete_or_malformed_settings_stay_verbatim() {
    for (key, bad) in [
        ("ShrS", Value::Integer(1)),
        ("ShrE", Value::Integer(3)),
        ("ShrE", Value::Integer(1)),
        ("ShrP", Value::List(vec![])),
        ("ShrP", Value::List(vec![point(0.0, 1.0), Value::Integer(2), point(0.0, 128.0)])),
        ("ShrP", Value::List(vec![point(0.0, 1.0), point(1.0, 1.0), point(0.0, 128.0)])),
        ("ShrP", Value::List(vec![point(0.0, 1.0), point(64.0, 60.0), point(0.0, 128.0)])),
        ("UndA", enumv("UndA", "other")),
        ("extra", Value::Boolean(true)),
    ] {
        let mut settings = measured();
        set(&mut settings, key, bad);
        let item = entry(settings);
        let f = filter_from_item(&item);
        assert_eq!(f.command, UNSUPPORTED_FILTER);
        assert_eq!(item_for_filter(&f).unwrap().to_bytes(), item.to_bytes());
    }
}

#[test]
fn unwritable_curves_still_warn() {
    for params in [json!({"points":[[0,0],[1,1]]}), json!({"points":[[0.7,0],[0.2,0]]}), json!({"points":[[0,0],[1,"bad"]]}), json!({"amount":100})] {
        let stack = FilterStack { filters: vec![shear(params)], ..Default::default() };
        let mut warnings = Vec::new();
        let fx = filter_fx(&stack, "Layer", &mut warnings);
        assert_eq!(warnings.len(), 1);
        assert!(filter_stack(&fx).filters.is_empty());
    }
}
