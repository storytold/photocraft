//! The Adaptive Wide Angle title names the document, not the layer it works on.

use super::*;
use crate::menu_catalog::CATALOG;
use serde_json::json;

fn app_with_named_layer(document: &str, layer: &str) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 160, "height": 100, "name": document})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#808080"})).unwrap();
    let active = app.session.active().unwrap().active_layer.expect("a layer is active");
    std::sync::Arc::make_mut(app.session.active_mut().unwrap().doc_mut()).layer_mut(active).expect("the active layer").name = layer.into();
    app
}

fn drawn_texts(app: &mut PhotocraftApp) -> Vec<String> {
    let ctx = app.ctx().clone();
    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1500.0, 950.0))), ..Default::default() };
    let mut texts = Vec::new();
    for _ in 0..3 {
        let mut output = ctx.run_ui(input.clone(), |ui| {
            ui.scope_builder(egui::UiBuilder::new(), |ui| {
                egui::Frame::central_panel(ui.style()).outer_margin(8.0).inner_margin(0.0).show(ui, |ui| {
                    app.framework.dialogs.run(ui);
                });
            });
        });
        fn collect_texts(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(text) => out.push(text.galley.text().trim().to_owned()),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect_texts(s, out)),
                _ => {}
            }
        }
        let mut found = Vec::new();
        for clipped in &output.shapes {
            collect_texts(&clipped.shape, &mut found);
        }
        output.textures_delta.clear();
        if found.iter().any(|t| t.starts_with("Adaptive Wide Angle")) {
            texts = found;
            break;
        }
        texts = found;
    }
    texts
}

fn title_of(app: &mut PhotocraftApp) -> String {
    drawn_texts(app).into_iter().find(|t| t.starts_with("Adaptive Wide Angle")).expect("the dialog draws its title")
}

#[test]
fn title_names_the_document_not_the_layer() {
    let mut app = app_with_named_layer("oracle-doc", "LayerThatIsNotTheTitle");
    let ctx = app.ctx().clone();
    open(&mut app, &ctx).unwrap();
    let title = title_of(&mut app);
    assert!(title.contains("oracle-doc"), "the title names the document: {title}");
    assert!(!title.contains("LayerThatIsNotTheTitle"), "the title must not name the layer: {title}");
    assert!(title.contains('%'), "the title still shows the zoom: {title}");
}

#[test]
fn title_names_the_document_for_a_smart_object() {
    let mut app = app_with_named_layer("smart-doc", "SmartLayerName");
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let ctx = app.ctx().clone();
    open(&mut app, &ctx).unwrap();
    let title = title_of(&mut app);
    assert!(title.contains("smart-doc"), "the title names the document: {title}");
    assert!(!title.contains("SmartLayerName"), "the title must not name the layer: {title}");
}

#[test]
fn filter_menu_puts_adaptive_wide_angle_after_filter_gallery_and_before_raw_develop() {
    let filter: Vec<_> = CATALOG.iter().filter(|e| e.0 == ["Filter"]).collect();
    let pos = |id: &str| filter.iter().position(|e| e.3 == id).unwrap_or_else(|| panic!("{id} is in the Filter menu"));
    let gallery = pos("filter.filterGallery");
    assert_eq!(pos("filter.adaptiveWideAngle"), gallery + 1, "Adaptive Wide Angle follows Filter Gallery directly");
    assert_eq!(pos("filter.cameraRaw"), gallery + 2, "RAW Develop Filter follows Adaptive Wide Angle");
    assert_eq!(filter[gallery + 3].3, "filter.lensCorrection", "the entries after them keep their order");
    assert_eq!(filter[pos("filter.adaptiveWideAngle")].2, Some("Cmd+Alt+Shift+A"));
    assert_eq!(filter[pos("filter.cameraRaw")].2, Some("Cmd+Shift+A"));
}
