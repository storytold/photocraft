//! #14769: the Image Size result sends the Scale Styles choice to the command.

use craft::ui::dialog::StackDialog as _;
use photocraft_color::{BlendMode, Color};
use photocraft_doc::{Effect, FxCommon, FxPaint, StrokeFx, StrokePosition};
use serde_json::json;

use super::{HostedImageSize, IMAGE_COMMAND, open, open_with};
use crate::PhotocraftApp;

#[test]
fn image_size_dialog_and_recorded_steps_apply_the_scale_styles_choice() {
    for (recorded, scale) in [(false, false), (false, true), (true, false)] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 80, "height": 40, "background": "transparent"})).unwrap();
        let layer = app.session.active().unwrap().doc.layers[0].id;
        app.session
            .edit("Style", |doc, _| {
                let effects = &mut doc.layer_mut(layer).unwrap().effects;
                effects.enabled = true;
                effects.items.push(Effect::Stroke(StrokeFx {
                    common: FxCommon::new(BlendMode::Normal, 1.0),
                    size: 10.0,
                    position: StrokePosition::Outside,
                    paint: FxPaint::Color(Color::rgb(0.0, 0.0, 1.0)),
                    overprint: false,
                    fill: Default::default(),
                }));
                Ok(())
            })
            .unwrap();
        let id = if recorded {
            open_with(&mut app, IMAGE_COMMAND, &json!({"width": 40, "height": 20, "scaleStyles": scale})).unwrap()
        } else {
            let id = open(&mut app, IMAGE_COMMAND).unwrap();
            let ctx = app.ctx().clone();
            for (field, value) in [("width", json!(40)), ("height", json!(20)), ("scaleStyles", json!(scale))] {
                app.framework.dialogs.set_json_field(&ctx, id, field, value).unwrap();
            }
            id
        };
        let fields = app.framework.dialogs.get_by_id::<HostedImageSize>(id).unwrap().json_fields().unwrap();
        assert_eq!(fields["scaleStyles"], json!(scale), "recorded={recorded}");
        crate::dialogs::testing::confirm(&mut app, id).unwrap();
        let doc = &app.session.active().unwrap().doc;
        assert_eq!(doc.size, photocraft_doc::Size::new(40, 20));
        let Effect::Stroke(stroke) = &doc.layer(layer).unwrap().effects.items[0] else { panic!("style lost") };
        assert_eq!(stroke.size, if scale { 5.0 } else { 10.0 }, "recorded={recorded}");
    }
}
