#[test]
fn add_noise_amount_uses_the_whole_track_evenly() {
    use craft::ui::patterns::form_dialogs::ParamKind;

    use crate::{PhotocraftApp, Services};

    const COMMAND: &str = "filter.noise.addNoise";

    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    let spec = photocraft_engine::commands::find(COMMAND).unwrap();
    let rows = super::filter_dialog::params(&mut app, COMMAND, spec.params);
    let ParamKind::Range { min, max, scale, .. } = rows.iter().find(|row| row.key == "amount").unwrap().kind else { panic!("Amount has no slider") };
    let range = min..=max;
    for (place, amount) in [(0.0, 0.1), (0.25, 100.0), (0.5, 200.0), (0.75, 300.0), (1.0, 400.0)] {
        let value = scale.value_at(&range, place);
        assert!((value - amount).abs() < 0.1, "at {place} the slider gives {value}");
        let position = scale.position(&range, amount);
        assert!((position - place).abs() < 0.001, "{amount} sits at {position}");
    }
}

/// The filter-layer dialogs (new and re-edited) give the Amount row the same linear track as the command dialog: the
/// midpoint is about 200 %. The test keeps the name it had when filter layers still used the logarithmic track.
#[test]
fn add_noise_filter_layer_amount_stays_logarithmic() {
    use craft::ui::patterns::form_dialogs::HostedParamDialog;
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use photocraft_doc::LayerId;
    use serde_json::json;

    use crate::{PhotocraftApp, Services};

    const NEW_LAYER: &str = "layer.newFilterLayer.noise.addNoise";

    for editing in [false, true] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
        app.use_en_us_number_region_in_raw_ui();
        app.run("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
        let id = if editing {
            let layer = app.run(NEW_LAYER, json!({"amount": 40.0})).unwrap()["layer"].as_u64().unwrap();
            super::filter_layer_dialog::open(&mut app, LayerId(layer)).unwrap().unwrap()
        } else {
            super::filter_dialog::open(&mut app, NEW_LAYER).unwrap()
        };
        let mut h = Harness::builder()
            .with_context(app.ctx().clone())
            .with_size(egui::vec2(1000.0, 900.0))
            .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| super::run(app, ui), app);
        PhotocraftApp::setup_context(&h.ctx, Default::default());
        h.run_steps(4);
        h.get_by_role(Role::Slider).click();
        h.run_steps(4);
        let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap();
        let amount = dialog.fields().number("amount").unwrap();
        assert!((195.0..205.0).contains(&amount), "the midpoint gives {amount} when editing = {editing}");
    }
}
