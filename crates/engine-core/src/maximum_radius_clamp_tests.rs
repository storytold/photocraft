use photocraft_algo::{FilterParams, Preserve};
use serde_json::{Value, json};

use crate::filters::{params_for, validate_params};

#[test]
fn maximum_clamps_out_of_range_script_radius() {
    crate::install().unwrap();

    for value in [0.0, -3.0, 0.1, 600.0] {
        validate_params("filter.other.maximum", &json!({ "radius": value, "preserve": "roundness" }))
            .expect("scripted out-of-range radius should pass validation");
    }

    assert_eq!(
        params_for("filter.other.maximum", &json!({ "radius": 0.0, "preserve": "roundness" })),
        Some(FilterParams::Maximum { radius: 0.2, preserve: Preserve::Roundness })
    );
    assert_eq!(
        params_for("filter.other.maximum", &json!({ "radius": -3.0, "preserve": "roundness" })),
        Some(FilterParams::Maximum { radius: 0.2, preserve: Preserve::Roundness })
    );
    assert_eq!(
        params_for("filter.other.maximum", &json!({ "radius": 600.0, "preserve": "roundness" })),
        Some(FilterParams::Maximum { radius: 500.0, preserve: Preserve::Roundness })
    );
    assert_eq!(
        params_for("filter.other.maximum", &json!({ "radius": 0.4, "preserve": "squareness" })),
        Some(FilterParams::Maximum { radius: 1.0, preserve: Preserve::Squareness })
    );
    assert_eq!(
        params_for("filter.other.maximum", &json!({ "radius": -3.0, "preserve": "squareness" })),
        Some(FilterParams::Maximum { radius: 1.0, preserve: Preserve::Squareness })
    );
}

#[test]
fn maximum_still_rejects_non_numeric_radius() {
    crate::install().unwrap();

    for bad in [json!("big"), json!(true), Value::Null, json!([]), json!({})] {
        assert!(
            validate_params("filter.other.maximum", &json!({ "radius": bad })).is_err(),
            "expected non-numeric radius {bad:?} to be rejected"
        );
    }
}
