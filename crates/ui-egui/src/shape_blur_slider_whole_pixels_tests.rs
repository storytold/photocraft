use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, ParamKind};
use serde_json::json;

use crate::dialogs::filter_dialog::{command_params, params};

#[test]
fn shape_blur_keeps_its_linear_track_and_applies_the_displayed_radius() {
    let command = "filter.blur.shapeBlur";
    let mut app = crate::PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    let rows = params(&mut app, command, photocraft_engine::commands::find(command).unwrap().params);
    let row = rows.iter().find(|p| p.key == "radius").unwrap();
    let ParamKind::Range { min, max, scale, .. } = &row.kind else { panic!("missing slider") };
    assert!((scale.value_at(&(*min..=*max), 0.5) - 502.5).abs() < 1e-6);

    let fields = DialogFields::from_pairs([("radius", FieldValue::Number(128.5))]);
    assert_eq!(command_params(command, &fields)["radius"], json!(128.0));
}
