use super::*;

fn grid_session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 800, "height": 600, "depth": 8, "background": "white"})).unwrap();
    s.edit("vertical grid line at x=50..=51", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        let black = photocraft_raster::from_rgba(&fmt, [0.0, 0.0, 0.0, 1.0]);
        for y in 0..600 {
            for x in 50..=51 {
                surf.write_pixel(x, y, &black);
            }
        }
        Ok(())
    })
    .unwrap();
    s
}

fn active_px(s: &Session, x: i32, y: i32) -> [f32; 4] {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y)
}

#[test]
fn green_magenta_param_sits_between_red_cyan_and_blue_yellow() {
    let _s = crate::session();
    let spec = specs().into_iter().find(|c| c.id == LENS).expect("lens correction spec");
    let red = spec.params.find("\"redCyan\":-100..100=0").expect("redCyan param");
    let green = spec.params.find("\"greenMagenta\":-100..100=0").expect("greenMagenta param");
    let blue = spec.params.find("\"blueYellow\":-100..100=0").expect("blueYellow param");
    assert!(red < green && green < blue, "expected redCyan < greenMagenta < blueYellow in {}", spec.params);

    assert!(crate::filters::validate_params(LENS, &json!({"greenMagenta": -100})).is_ok());
    assert!(crate::filters::validate_params(LENS, &json!({"greenMagenta": 0})).is_ok());
    assert!(crate::filters::validate_params(LENS, &json!({"greenMagenta": 100})).is_ok());
    assert!(crate::filters::validate_params(LENS, &json!({"greenMagenta": 101})).is_err());
    assert!(crate::filters::validate_params(LENS, &json!({"greenMagenta": -101})).is_err());
}

#[test]
fn positive_and_negative_green_magenta_move_red_and_blue_around_green() {
    // +100 enlarges red and blue (moves the grid line at x=50..=51 outward toward x=49)
    // while leaving green on x=50..=51.
    let mut pos = grid_session();
    let r_pos = pos.execute(LENS, json!({"greenMagenta": 100, "autoScale": true})).unwrap();
    assert_eq!(r_pos["scale"].as_f64().unwrap(), 100.0);
    let p49 = active_px(&pos, 49, 300);
    let p50 = active_px(&pos, 50, 300);
    let p51 = active_px(&pos, 51, 300);
    assert!(p49[1] > 0.95 && p50[1] < 0.05 && p51[1] < 0.05, "green stays on x=50..=51: {p49:?} {p50:?} {p51:?}");
    assert!(p49[0] < 0.1 && p49[2] < 0.1, "red and blue move outward onto x=49: {p49:?}");
    assert!(p51[0] > 0.9 && p51[2] > 0.9, "red and blue leave x=51: {p51:?}");
    assert!((p49[0] - p49[2]).abs() < 1e-3 && (p50[0] - p50[2]).abs() < 1e-3);

    // -100 mirrors +100: moves red and blue inward toward the centre (onto x=52)
    // while leaving green on x=50..=51.
    let mut neg = grid_session();
    neg.execute(LENS, json!({"greenMagenta": -100})).unwrap();
    let n50 = active_px(&neg, 50, 300);
    let n51 = active_px(&neg, 51, 300);
    let n52 = active_px(&neg, 52, 300);
    assert!(n50[1] < 0.05 && n51[1] < 0.05 && n52[1] > 0.95, "green stays on x=50..=51: {n50:?} {n51:?} {n52:?}");
    assert!(n52[0] < 0.1 && n52[2] < 0.1, "red and blue move inward onto x=52: {n52:?}");
    assert!(n50[0] > 0.9 && n50[2] > 0.9, "red and blue leave x=50: {n50:?}");
    assert!((n52[0] - n52[2]).abs() < 1e-3);

    // With Auto Scale on, -100 enlarges the frame so red and blue stay inside the borders.
    let mut neg_auto = grid_session();
    let r_neg = neg_auto.execute(LENS, json!({"greenMagenta": -100, "autoScale": true})).unwrap();
    assert!(r_neg["scale"].as_f64().unwrap() > 100.0, "autoScale should enlarge for -100: {r_neg}");
    assert!(active_px(&neg_auto, 0, 0)[3] > 0.99);
}

#[test]
fn omitting_green_magenta_matches_zero() {
    let mut omitted = grid_session();
    omitted.execute(LENS, json!({"redCyan": 25, "blueYellow": -15})).unwrap();
    let mut zero = grid_session();
    zero.execute(LENS, json!({"redCyan": 25, "greenMagenta": 0, "blueYellow": -15})).unwrap();

    let a = omitted.active().unwrap();
    let b = zero.active().unwrap();
    let sa = a.doc.layer(a.active_layer.unwrap()).unwrap().surface().unwrap();
    let sb = b.doc.layer(b.active_layer.unwrap()).unwrap().surface().unwrap();
    assert_eq!(sa.read_region(a.doc.bounds()), sb.read_region(b.doc.bounds()));
}

#[test]
fn green_magenta_persists_and_edits_on_smart_filter() {
    let mut s = grid_session();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let r = s.execute(LENS, json!({"greenMagenta": 100})).unwrap();
    assert_eq!(r["params"]["greenMagenta"], json!(100));
    let p49 = active_px(&s, 49, 300);
    assert!(p49[0] < 0.1 && p49[2] < 0.1 && p49[1] > 0.95, "{p49:?}");

    let layer = r["layer"].clone();
    s.execute("layer.smartFilter.setParams", json!({"layer": layer, "index": 0, "params": {"greenMagenta": -100}})).unwrap();
    let n52 = active_px(&s, 52, 300);
    assert!(n52[0] < 0.1 && n52[2] < 0.1 && n52[1] > 0.95, "{n52:?}");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn batch_lens_correction_forwards_green_magenta() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("grid.png");
    let output = dir.path().join("out");

    let mut source = grid_session();
    crate::file_cmds::save_doc(&source.active().unwrap().doc, input.to_str().unwrap(), None).unwrap();

    let res = source.execute(LENS_BATCH, json!({"files": [input], "output": output, "profile": "none", "greenMagenta": 100})).unwrap();
    assert!(res["errors"].as_array().unwrap().is_empty(), "{res}");

    let out_path = output.join("grid.png");
    let doc = photocraft_io::import(out_path.to_str().unwrap(), &std::fs::read(&out_path).unwrap()).unwrap().document;
    let surf = doc.layers.iter().find_map(Layer::surface).unwrap();
    let p49 = surf.rgba(49, 300);
    let p51 = surf.rgba(51, 300);
    assert!(p49[0] < 0.1 && p49[2] < 0.1 && p49[1] > 0.95, "batch +100 moves red/blue outward: {p49:?}");
    assert!(p51[0] > 0.9 && p51[2] > 0.9 && p51[1] < 0.05, "batch +100 keeps green on x=51: {p51:?}");
}
