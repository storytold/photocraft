use super::{adjustment_of, doc, paint, session};
use crate::{Session, adjust_params};
use photocraft_doc::{ColorMode, LayerId};
use serde_json::{Value, json};

fn grain(s: &mut Session, params: Value) -> LayerId {
    let result = s.execute("layer.newAdjustmentLayer.grain", params).unwrap();
    LayerId(result["layer"].as_u64().unwrap())
}

fn seed(s: &Session, layer: LayerId) -> i64 {
    adjust_params::to_params(&adjustment_of(s, layer))["seed"].as_i64().unwrap_or(0)
}

#[test]
fn grain_seed_is_stable_from_the_first_preview_and_survives_reset() {
    let mut s = session(8, "rgb");
    let menu_layer = grain(&mut s, json!({}));
    assert_eq!(seed(&s, menu_layer), 0);
    let layer = grain(&mut s, json!({"amount": 0}));
    assert_eq!(seed(&s, layer), 0);
    s.execute("layer.setAdjustment", json!({"layer": layer.0, "size": 55})).unwrap();
    assert_eq!(seed(&s, layer), 0);

    let base = adjustment_of(&s, layer);
    let params = adjust_params::to_params(&base);
    assert_eq!(adjust_params::from_params("grain", &params, None, ColorMode::Rgb).unwrap(), base);
    let preview = |amount| {
        let adj = adjust_params::layer_from_params("grain", &json!({"amount": amount}), &base, ColorMode::Rgb, layer).unwrap();
        adjust_params::to_params(&adj)["seed"].as_i64().unwrap()
    };
    let assigned = preview(49);
    assert_ne!(assigned, 0);
    assert_eq!(preview(50), assigned);
    s.execute("layer.setAdjustment", json!({"layer": layer.0, "amount": 50})).unwrap();
    assert_eq!(seed(&s, layer), assigned);

    s.execute("edit.undo", json!({})).unwrap();
    assert_eq!(seed(&s, layer), 0);
    s.execute("edit.redo", json!({})).unwrap();
    assert_eq!(seed(&s, layer), assigned);

    s.execute("layer.setAdjustment", json!({"layer": layer.0, "amount": 0})).unwrap();
    assert_eq!(seed(&s, layer), assigned);
    s.execute("layer.setAdjustment", json!({"layer": layer.0, "amount": 80, "roughness": 90})).unwrap();
    assert_eq!(seed(&s, layer), assigned);
    s.execute("layer.setAdjustment", json!({"layer": layer.0})).unwrap();
    assert_eq!(seed(&s, layer), assigned);

    let copied = s.execute("layer.duplicate", json!({"layer": layer.0})).unwrap();
    let copied = LayerId(copied["layer"].as_u64().unwrap());
    assert_ne!(copied, layer);
    assert_eq!(adjustment_of(&s, copied), adjustment_of(&s, layer));
}

#[test]
fn script_creation_allocates_a_seed_unless_it_receives_an_integer() {
    let mut s = session(8, "rgb");
    let first = grain(&mut s, json!({"amount": 60}));
    let second = grain(&mut s, json!({"amount": 60}));
    assert_ne!(seed(&s, first), 0);
    assert_ne!(seed(&s, second), 0);
    assert_ne!(seed(&s, first), seed(&s, second));

    let prior = seed(&s, first);
    s.execute("file.new", json!({"width": 48, "height": 32, "depth": 8, "mode": "rgb"})).unwrap();
    let other_document = grain(&mut s, json!({"amount": 60}));
    assert_ne!(seed(&s, other_document), prior);

    let pinned_zero = grain(&mut s, json!({"amount": 0, "seed": 0}));
    s.execute("layer.setAdjustment", json!({"layer": pinned_zero.0, "amount": 50})).unwrap();
    assert_eq!(seed(&s, pinned_zero), 0);
    for invalid in [json!(1.5), json!(2_147_483_648_i64), json!("12")] {
        assert!(s.execute("layer.setAdjustment", json!({"layer": pinned_zero.0, "seed": invalid})).is_err());
    }
    assert_eq!(seed(&s, pinned_zero), 0);
}

#[test]
fn different_grain_seeds_change_the_pattern_with_comparable_spread() {
    let mut s = session(16, "rgb");
    paint(&mut s, |_, _| [0.5, 0.5, 0.5, 1.0]);
    let layer = grain(&mut s, json!({"amount": 80, "size": 25, "roughness": 50, "seed": i32::MIN}));
    let first = photocraft_compose::flatten(doc(&s)).px.clone();
    // Consecutive large integers must not be collapsed into a single floating-point seed.
    s.execute("layer.setAdjustment", json!({"layer": layer.0, "seed": i32::MIN + 1})).unwrap();
    let second = photocraft_compose::flatten(doc(&s)).px.clone();
    assert_ne!(first, second);

    let deviation = |pixels: &[[f32; 4]]| {
        let n = pixels.len() as f32;
        let mean = pixels.iter().map(|p| p[0]).sum::<f32>() / n;
        (pixels.iter().map(|p| (p[0] - mean).powi(2)).sum::<f32>() / n).sqrt()
    };
    let (first_sd, second_sd) = (deviation(&first), deviation(&second));
    assert!(first_sd > 0.0 && (first_sd - second_sd).abs() < first_sd * 0.15, "{first_sd} versus {second_sd}");

    s.execute("layer.setAdjustment", json!({"layer": layer.0, "seed": i32::MIN})).unwrap();
    assert_eq!(photocraft_compose::flatten(doc(&s)).px, first);
}

#[test]
fn reactivating_a_legacy_grain_layer_reuses_its_original_pattern() {
    let mut s = session(16, "rgb");
    paint(&mut s, |_, _| [0.5, 0.5, 0.5, 1.0]);
    let layer = s
        .edit("Legacy Grain fixture", |document, active| {
            let legacy = photocraft_doc::Layer::new(
                "Legacy Grain",
                photocraft_doc::LayerContent::Adjustment(photocraft_doc::Adjustment::Grain {
                    amount: 50.0,
                    size: 25.0,
                    roughness: 50.0,
                    monochrome: true,
                    seed: None,
                }),
            );
            let id = legacy.id;
            document.layers.push(legacy);
            *active = Some(id);
            Ok(id)
        })
        .unwrap();
    let original = photocraft_compose::flatten(doc(&s)).px.clone();
    s.execute("layer.setAdjustment", json!({"layer": layer.0, "amount": 0})).unwrap();
    s.execute("layer.setAdjustment", json!({"layer": layer.0, "amount": 50})).unwrap();
    assert_eq!(photocraft_compose::flatten(doc(&s)).px, original);
}
