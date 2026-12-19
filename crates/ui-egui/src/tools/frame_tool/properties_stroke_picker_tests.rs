//! #2144: the stroke well of the Frame section in Properties opens the app's Color Picker, with OK and Cancel.
use super::*;
use crate::i18n::Lang;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

fn stroke_of(app: &PhotocraftApp, id: LayerId) -> photocraft_doc::ShapeStroke {
    app.session.active().unwrap().doc.layer(id).unwrap().frame.as_ref().unwrap().stroke.clone().expect("the frame has a stroke")
}

#[test]
fn the_properties_stroke_well_opens_the_color_picker_and_ok_sets_the_frames_stroke() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 300, "height": 200, "background": "white"})).unwrap();
    let id = LayerId(app.run("layer.new.frame", json!({"x": 20, "y": 20, "width": 100, "height": 80})).unwrap()["layer"].as_u64().unwrap());
    app.run("layer.frame.set", json!({"layer": id.0, "stroke": {"color": [0.0, 0.0, 1.0, 0.5], "width": 6.0, "align": "inside"}})).unwrap();
    let before = stroke_of(&app, id);
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(400.0, 600.0)).build_ui_state(
        |ui, app| {
            let _language = crate::i18n::language_scope(Lang::EN);
            let layer = app.session.active().and_then(|st| st.doc.layer(id)).cloned();
            if let Some(layer) = layer {
                properties(app, ui, &layer);
            }
            crate::dialogs::run(app, ui);
        },
        app,
    );
    h.run_steps(3);

    for confirm in [false, true] {
        h.get_by_role_and_label(egui::accesskit::Role::ColorWell, "Stroke Color").click();
        h.run_steps(3);
        let dialog = crate::color_picker_ui::top(h.state()).expect("the well opens the Color Picker");
        crate::color_picker_ui::testing::set_color(h.state_mut(), dialog, "#ff0000");
        let ctx = h.ctx.clone();
        if confirm {
            crate::dialogs::confirm(h.state_mut(), &ctx, dialog).unwrap();
        } else {
            crate::dialogs::cancel(h.state_mut(), &ctx, dialog).unwrap();
            assert_eq!(stroke_of(h.state(), id), before, "Cancel leaves the stroke as it was");
        }
        h.run_steps(3);
        assert!(crate::color_picker_ui::top(h.state()).is_none(), "the picker closed");
    }

    let after = stroke_of(h.state(), id);
    let photocraft_doc::Fill::Solid(color) = after.paint else { panic!("a solid stroke") };
    let photocraft_doc::Fill::Solid(old) = before.paint else { panic!("a solid stroke") };
    assert_ne!(color.to_rgb(), old.to_rgb(), "OK changed the colour");
    assert_eq!(color.to_rgb(), photocraft_doc::Color::rgba(1.0, 0.0, 0.0, 1.0).to_rgb(), "to the picked one");
    assert_eq!((after.width, after.align, color.alpha), (before.width, before.align, old.alpha), "width, alignment and alpha stay");
}
