use photocraft_doc::{BlendMode, LayerContent, SmartFilter, SmartSource};
use serde_json::json;

#[test]
fn embed_all_linked_reports_each_retained_filter_once_and_keeps_clean_embeds_quiet() {
    const FILTER: &str = "Retained bulk fixture filter";
    let directory = tempfile::tempdir().unwrap();
    let ctx = egui::Context::default();
    for retain_filter in [false, true] {
        let mut app = super::app();
        app.run("file.new", json!({"width": 32, "height": 24})).unwrap();
        let mut ids = Vec::new();
        for index in 0..2 {
            app.run("layer.new.layer", json!({})).unwrap();
            app.session
                .edit("Fill fixture layer", |doc, active| {
                    doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(2, 2, 10, 10), &[1.0, 0.0, 0.0, 1.0]);
                    Ok(())
                })
                .unwrap();
            app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
            let path = directory.path().join(format!("{retain_filter}-{index}.pcraft"));
            app.run("layer.smartObjects.convertToLinked", json!({"path": path.to_str().unwrap()})).unwrap();
            let id = app.session.active().unwrap().active_layer.unwrap();
            ids.push(id);
            if retain_filter {
                app.session
                    .edit("Retain an unsupported filter", |doc, _| {
                        let Some(LayerContent::Smart(smart)) = doc.layer_mut(id).map(|layer| &mut layer.content) else {
                            return Err(photocraft_engine::EngineError::NoLayer(id));
                        };
                        smart.smart_filters.push(SmartFilter {
                            command: "filter.fixtureUnsupported".into(),
                            params: json!({"name": FILTER}),
                            blend: BlendMode::Normal,
                            opacity: 1.0,
                            visible: true,
                        });
                        Ok(())
                    })
                    .unwrap();
            }
        }
        let notices_before = app.ui.notices.len();
        let history_before = app.session.active().unwrap().history.past_len();
        let reply = crate::menus::invoke(&mut app, &ctx, "layer.smartObjects.embedAllLinked", json!({})).unwrap();

        let state = app.session.active().unwrap();
        assert_eq!(state.history.past_len(), history_before + 1);
        let embedded = reply["embedded"].as_array().unwrap();
        assert_eq!(embedded.len(), ids.len());
        for id in ids {
            assert!(embedded.contains(&json!(id.0)));
            assert!(matches!(&state.doc.layer(id).unwrap().content, LayerContent::Smart(smart) if matches!(smart.source, SmartSource::Embedded { .. })));
        }
        let warnings = reply["warnings"].as_array().unwrap();
        assert_eq!(warnings.len(), usize::from(retain_filter));
        assert_eq!(app.ui.notices.len(), notices_before + warnings.len());
        if retain_filter {
            let warning = warnings[0].as_str().unwrap();
            assert!(warning.contains(FILTER) && warning.contains("not applied"));
            assert_eq!(app.ui.notices[notices_before].lines, [warning.to_owned()]);
            assert!(app.ui.status.contains(warning));
        }
    }
}
