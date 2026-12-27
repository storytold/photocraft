use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{Param, ParamKind};
use serde_json::{Value, json};

use super::channel_form;
use crate::PhotocraftApp;

const CALC: &str = "image.calculations";

fn run(app: &mut PhotocraftApp, command: &str, params: Value) -> Value {
    app.run(command, params).unwrap_or_else(|error| panic!("{command}: {error}"))
}

fn documents() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    run(&mut app, "file.new", json!({"width": 8, "height": 6, "name": "other"}));
    run(&mut app, "file.new", json!({"width": 16, "height": 12, "mode": "gray", "name": "gray", "background": "#808080"}));
    run(&mut app, "file.new", json!({"width": 16, "height": 12, "depth": 16, "name": "rgb16"}));
    run(&mut app, "file.new", json!({"width": 16, "height": 12, "name": "source", "background": "#409080"}));
    run(&mut app, "layer.new.layer", json!({"name": "S1"}));
    run(&mut app, "edit.fill", json!({"color": "#006000"}));
    run(&mut app, "file.new", json!({"width": 16, "height": 12, "name": "target", "background": "#80c864"}));
    run(&mut app, "layer.new.layer", json!({"name": "Top"}));
    run(&mut app, "layer.new.layer", json!({"name": "Masked"}));
    run(&mut app, "layer.layerMask.revealAll", json!({}));
    run(&mut app, "layer.select", json!({"name": "Background"}));
    app.sync_views();
    app
}

fn labels<'a>(params: &'a [Param], key: &str) -> Vec<&'a str> {
    let row = params.iter().find(|row| row.key == key).unwrap();
    let ParamKind::Choice { options, .. } = &row.kind else { panic!("{key} is a choice") };
    options.iter().map(|(_, label)| label.as_str()).collect()
}

fn open(app: &mut PhotocraftApp) -> DialogId {
    let ctx = app.ctx().clone();
    let reply = crate::menus::invoke(app, &ctx, CALC, json!({})).unwrap();
    crate::dialogs::testing::show(app);
    app.framework
        .dialogs
        .open_dialogs()
        .into_iter()
        .map(|dialog| dialog.id)
        .find(|id| Some(id.value().to_string().as_str()) == reply["dialog"].as_str())
        .unwrap()
}

fn set(app: &mut PhotocraftApp, id: DialogId, key: &str, value: Value) -> Result<(), String> {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, key, value)
}

fn fields(app: &PhotocraftApp, id: DialogId) -> Value {
    app.framework.dialogs.open_dialogs().into_iter().find(|dialog| dialog.id == id).unwrap().fields.unwrap()
}

#[test]
fn documents_follow_opening_order_and_layers_follow_stack_order() {
    let mut app = documents();
    let ty = run(&mut app, "type.create", json!({"size": 10, "x": 2, "y": 12, "text": "Lettering"}));
    run(&mut app, "layer.select", json!({"name": "Background"}));
    let background = app.session.active().unwrap().active_layer.unwrap().0;
    let title = app.session.active().unwrap().doc.layer(photocraft_doc::LayerId(ty["layer"].as_u64().unwrap())).unwrap().name.clone();

    // Moving a tab changes workspace indices, while the lists stay in opening order.
    app.session.move_document(4, 0).unwrap();
    let (params, initial) = channel_form(&app, CALC).unwrap();
    for key in ["source1Document", "source2Document"] {
        assert_eq!(labels(&params, key), ["gray", "source", "target"]);
        assert_eq!(initial.text(key), Some("0"));
    }
    for key in ["source1Layer", "source2Layer"] {
        let layer_labels = labels(&params, key);
        assert_eq!(layer_labels.first(), Some(&"Merged"));
        assert!(layer_labels.contains(&title.as_str()), "type layers appear in the picker");
        assert_eq!(layer_labels.into_iter().filter(|name| *name != title).collect::<Vec<_>>(), ["Merged", "Masked", "Top", "Background"]);
    }
    assert_eq!(initial.text("source1Layer"), Some("merged"));
    assert_eq!(initial.text("source2Layer"), Some(background.to_string().as_str()));
}

#[test]
fn either_document_picker_refreshes_its_own_layer_and_channel() {
    let mut app = documents();
    let id = open(&mut app);
    let before = fields(&app, id);

    set(&mut app, id, "source1Document", json!("1")).unwrap();
    assert!(set(&mut app, id, "source1Layer", json!("merged")).is_err(), "one layer leaves no Merged choice");
    assert!(set(&mut app, id, "source1Channel", json!("Red")).is_err(), "Red is unavailable in grayscale");
    let changed = fields(&app, id);
    assert_eq!(changed["source1Layer"], app.session.documents()[1].doc.layers[0].id.0.to_string());
    assert_eq!(changed["source1Channel"], "Gray");
    for key in ["source2Document", "source2Layer", "source2Channel"] {
        assert_eq!(changed[key], before[key], "{key} stays independent");
    }

    let source = &app.session.documents()[3].doc;
    let layer = source.layers.last().unwrap().id.0.to_string();
    set(&mut app, id, "source2Document", json!("3")).unwrap();
    set(&mut app, id, "source2Layer", json!(layer)).unwrap();
    set(&mut app, id, "source2Channel", json!("Green")).unwrap();
    let changed = fields(&app, id);
    assert_eq!(changed["source2Layer"], layer);
    assert_eq!(changed["source2Channel"], "Green");
    assert_eq!(changed["source1Channel"], "Gray");
}

#[test]
fn cross_document_preview_and_ok_compute_the_same_plane_as_the_command() {
    let mut app = documents();
    let id = open(&mut app);
    let ctx = app.ctx().clone();
    let preview = |app: &mut PhotocraftApp| {
        crate::canvas::ensure_filter_preview(app, 4, &ctx).expect("the selected sources preview on the target");
        let doc = app.filter_preview.as_ref().unwrap().result.as_ref().unwrap();
        photocraft_compose::flatten(doc).px.iter().map(|pixel| pixel[0]).collect::<Vec<_>>()
    };
    let before = preview(&mut app);
    let gray = app.session.documents()[1].doc.layers[0].id.0;
    let s1 = app.session.documents()[3].doc.layers.last().unwrap().id.0;
    for (key, value) in [
        ("source1Document", json!("1")),
        ("source2Document", json!("3")),
        ("source2Layer", json!(s1.to_string())),
        ("source2Channel", json!("Green")),
        ("source2Invert", json!(true)),
    ] {
        set(&mut app, id, key, value).unwrap();
    }
    let shown = preview(&mut app);
    assert_ne!(shown, before, "changing the source changes the canvas preview");

    // Move the selected external source while the form still owns its original choices.
    assert_eq!(app.session.move_document(3, 0), Some(0));
    assert_eq!(preview(&mut app), shown, "reordering tabs keeps both source instances");
    crate::dialogs::confirm(&mut app, &ctx, id).expect("OK accepts both source specifications");
    let via_dialog = app.session.active().unwrap().doc.channels.last().unwrap().surface.read_region(app.session.active().unwrap().doc.bounds());
    run(
        &mut app,
        CALC,
        json!({
            "source1": {"document": 2, "layer": gray, "channel": "Gray", "invert": false},
            "source2": {"document": 0, "layer": s1, "channel": "Green", "invert": true},
            "blending": "multiply",
            "result": "newChannel",
        }),
    );
    let doc = &app.session.active().unwrap().doc;
    let direct = doc.channels.last().unwrap().surface.read_region(doc.bounds());
    assert_eq!(via_dialog, direct);
    assert_eq!(shown.len(), direct.len());
    assert!(shown.iter().zip(&direct).all(|(shown, direct)| (shown - direct).abs() <= 1.0 / 255.0));
}

#[test]
fn accessible_source_dropdowns_expose_the_options_and_accept_keyboard_selection() {
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    let app = documents();
    let ctx = app.ctx().clone();
    let mut h = Harness::builder()
        .with_context(ctx.clone())
        .with_size(egui::vec2(1400.0, 900.0))
        .with_max_steps(64)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    crate::menus::invoke(h.state_mut(), &ctx, CALC, json!({})).unwrap();
    h.run_steps(4);

    let combo = |h: &Harness<'static, Box<PhotocraftApp>>, label: &str| h.get_by_role_and_label(Role::ComboBox, label).value().unwrap_or_default();
    assert_eq!(combo(&h, "Source 1"), "target");
    assert_eq!(combo(&h, "Source 2"), "target");
    h.get_by_role_and_label(Role::ComboBox, "Source 1").click();
    h.run_steps(2);
    let names: Vec<_> = h.query_all_by_role(Role::ListBoxOption).filter_map(|option| option.accesskit_node().label()).collect();
    assert_eq!(names, ["gray", "source", "target"]);
    h.key_press(egui::Key::Home);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);

    assert_eq!(combo(&h, "Source 1"), "gray");
    assert_eq!(combo(&h, "Source 1 Layer"), "Background");
    let channel = h.query_all_by_role_and_label(Role::ComboBox, "Channel").next().expect("Source 1 Channel");
    assert_eq!(channel.value().as_deref(), Some("Gray"));
    assert_eq!(combo(&h, "Source 2"), "target");
    assert!(h.get_by_role_and_label(Role::ComboBox, "Source 1").is_focused());
}

#[test]
fn replacing_a_source_with_the_same_document_id_refuses_preview_and_ok() {
    let mut app = documents();
    let id = open(&mut app);
    set(&mut app, id, "source1Document", json!("3")).unwrap();
    let target = app.session.active_tracked().unwrap().source();
    let before = app.session.active().unwrap().doc.channels.len();
    let original = app.session.documents()[3].doc.id;
    let old_instance = app.session.documents()[3].source();
    let closed = app.session.close(3).unwrap();
    let replacement = app.session.add_document((*closed.doc).clone(), None);
    assert_eq!(app.session.documents()[replacement].doc.id, original);
    assert_ne!(app.session.documents()[replacement].source(), old_instance);
    let target_index = app.session.documents().iter().position(|doc| doc.source() == target).unwrap();
    assert!(app.session.set_active(target_index));

    let ctx = app.ctx().clone();
    assert!(crate::canvas::ensure_filter_preview(&mut app, target_index, &ctx).is_none());
    assert!(crate::dialogs::confirm(&mut app, &ctx, id).is_err());
    assert_eq!(app.session.active().unwrap().doc.channels.len(), before);
}

#[test]
fn nested_active_layer_is_selectable_and_the_default_for_source_two() {
    let mut app = documents();
    run(&mut app, "layer.new.layer", json!({"name": "Nested source"}));
    let inner = app.session.active().unwrap().active_layer.unwrap();
    run(&mut app, "layer.new.groupFromLayers", json!({"layer": inner.0}));
    run(&mut app, "layer.select", json!({"name": "Nested source"}));
    let (params, initial) = channel_form(&app, CALC).unwrap();
    assert_eq!(initial.text("source1Layer"), Some("merged"));
    assert_eq!(initial.text("source2Layer"), Some(inner.0.to_string().as_str()));
    assert!(labels(&params, "source1Layer").contains(&"Nested source"));
    assert!(labels(&params, "source2Layer").contains(&"Nested source"));
}

#[test]
fn switching_source_two_from_merged_uses_the_new_documents_active_layer() {
    let mut app = documents();
    let id = open(&mut app);
    set(&mut app, id, "source2Layer", json!("merged")).unwrap();
    let before = fields(&app, id);
    let new_layer = app.session.documents()[3].active_layer.unwrap();
    set(&mut app, id, "source2Document", json!("3")).unwrap();
    let after = fields(&app, id);
    assert_eq!(after["source2Layer"], new_layer.0.to_string());
    for key in ["source1Document", "source1Layer", "source1Channel"] {
        assert_eq!(after[key], before[key], "{key} is unaffected");
    }
}

#[test]
fn source_channels_match_the_readable_planes_of_the_selected_layer() {
    let mut app = documents();
    run(&mut app, "layer.select", json!({"name": "Masked"}));
    let masked = app.session.active().unwrap().active_layer.unwrap().0;
    let (rows, _) = channel_form(&app, CALC).unwrap();
    assert!(!labels(&rows, "source1Channel").contains(&"Layer Mask"), "Merged does not inherit the active layer mask");
    assert!(labels(&rows, "source2Channel").contains(&"Red"));
    assert!(labels(&rows, "source2Channel").contains(&"Layer Mask"));

    run(&mut app, "layer.newAdjustmentLayer.brightnessContrast", json!({}));
    let adjustment = app.session.active().unwrap().active_layer.unwrap().0;
    let id = open(&mut app);
    set(&mut app, id, "source2Layer", json!(adjustment.to_string())).unwrap();
    assert!(set(&mut app, id, "source2Channel", json!("Red")).is_err(), "adjustments have no native colour plane");
    set(&mut app, id, "source2Channel", json!("transparency")).unwrap();
    set(&mut app, id, "source2Layer", json!(masked.to_string())).unwrap();
    set(&mut app, id, "source2Channel", json!("mask")).unwrap();
}

fn proxy_fixture(size: u32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    for name in ["Source", "Target"] {
        run(&mut app, "file.new", json!({"width": size, "height": size, "name": name, "background": "#ffffff"}));
    }
    app.sync_views();
    app.preview_test_area_multiplier = 4096;
    app.ui.views[1].zoom = 0.05;
    app
}

fn reduced_preview(app: &mut PhotocraftApp, id: DialogId, source: usize, document: usize, layer: &str) {
    set(app, id, &format!("source{source}Document"), json!(document.to_string())).unwrap();
    set(app, id, &format!("source{source}Layer"), json!(layer)).unwrap();
    set(app, id, &format!("source{source}Channel"), json!("Red")).unwrap();
}

fn shown_plane(app: &mut PhotocraftApp) -> (u32, Vec<f32>) {
    let ctx = app.ctx().clone();
    let index = app.session.active_index().unwrap();
    crate::canvas::ensure_filter_preview(app, index, &ctx).expect("Calculations publishes a preview");
    let preview = app.filter_preview.as_ref().unwrap();
    let doc = preview.result.as_ref().unwrap();
    (preview.key.k, photocraft_compose::flatten(doc).px.iter().map(|pixel| pixel[0]).collect())
}

fn assert_plane_matches_ok(app: &mut PhotocraftApp, id: DialogId, expected: Vec<f32>) {
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(app, &ctx, id).expect("the source remains available on OK");
    let doc = &app.session.active().unwrap().doc;
    let actual = doc.channels.last().unwrap().surface.read_region(doc.bounds());
    assert_eq!(expected.len(), actual.len());
    assert!(expected.iter().zip(&actual).all(|(preview, committed)| (preview - committed).abs() <= 1.0 / 255.0));
}

#[test]
fn only_the_selected_merged_stroke_requires_an_exact_calculations_preview() {
    let mut app = proxy_fixture(64);
    app.session.set_active(0);
    run(&mut app, "layer.new.layer", json!({"name": "Stroke pixels"}));
    run(&mut app, "select.rect", json!({"x": 42, "y": 42, "width": 12, "height": 12}));
    run(&mut app, "edit.fill", json!({"color": "#ffffff"}));
    run(&mut app, "select.deselect", json!({}));
    run(&mut app, "layer.layerStyle.stroke", json!({"size": 4, "color": "#000000", "position": "outside"}));
    let raster = app.session.active().unwrap().active_layer.unwrap().0.to_string();
    app.session.set_active(1);
    let bg = app.session.active().unwrap().active_layer.unwrap().0.to_string();
    let id = open(&mut app);
    reduced_preview(&mut app, id, 1, 1, &bg);
    reduced_preview(&mut app, id, 2, 1, &bg);
    assert!(shown_plane(&mut app).0 > 1, "the unselected stroke does not hold back the proxy");
    reduced_preview(&mut app, id, 1, 0, &raster);
    assert!(shown_plane(&mut app).0 > 1, "a native raster read ignores its layer styling");
    reduced_preview(&mut app, id, 1, 0, "merged");
    let (k, shown) = shown_plane(&mut app);
    assert_eq!(k, 1);
    assert!(shown[47 * 64 + 40] < shown[47 * 64 + 32], "outside stroke is visible at its original width");
    assert_plane_matches_ok(&mut app, id, shown);
}

#[test]
fn an_uncached_calculations_shape_keeps_its_position_on_either_source() {
    for slot in [1, 2] {
        let mut app = proxy_fixture(64);
        let shape_doc = usize::from(slot == 2);
        app.session.set_active(shape_doc);
        let shape = run(&mut app, "shape.create", json!({"kind": "rect", "rect": [46, 44, 10, 10], "fill": "#ff0000"}));
        let shape = photocraft_doc::LayerId(shape["layer"].as_u64().unwrap());
        app.session
            .edit("Uncached shape", |doc, _| {
                let photocraft_doc::LayerContent::Shape(shape) = &mut doc.layer_mut(shape).unwrap().content else {
                    return Err(photocraft_engine::EngineError::Other("fixture did not create a shape".into()));
                };
                shape.cache = None;
                Ok(())
            })
            .unwrap();
        let white = app.session.documents()[1 - shape_doc].doc.layers[0].id.0.to_string();
        app.session.set_active(1);
        let id = open(&mut app);
        reduced_preview(&mut app, id, 3 - slot, 1 - shape_doc, &white);
        reduced_preview(&mut app, id, slot, shape_doc, &shape.0.to_string());
        set(&mut app, id, "blending", json!("multiply")).unwrap();
        let (k, shown) = shown_plane(&mut app);
        assert_eq!(k, 1);
        assert!(shown[49 * 64 + 51] > shown[10 * 64 + 10], "shape is at its original pixel coordinates");
        assert_plane_matches_ok(&mut app, id, shown);
    }
}

#[test]
fn a_merged_pattern_calculations_preview_keeps_the_pattern_at_its_document_scale() {
    let mut app = proxy_fixture(64);
    app.session.set_active(0);
    run(&mut app, "layer.newFillLayer.pattern", json!({"pattern": "Checkerboard", "scale": 150, "phase": [3, -4]}));
    let white = app.session.documents()[1].doc.layers[0].id.0.to_string();
    app.session.set_active(1);
    let id = open(&mut app);
    reduced_preview(&mut app, id, 1, 0, "merged");
    reduced_preview(&mut app, id, 2, 1, &white);
    set(&mut app, id, "blending", json!("multiply")).unwrap();

    let (k, shown) = shown_plane(&mut app);
    assert_eq!(k, 1, "procedural pattern placement does not shrink with the preview");
    let (low, high) = shown.iter().copied().fold((1.0f32, 0.0f32), |(low, high), pixel| (low.min(pixel), high.max(pixel)));
    assert!(high - low > 0.1, "the test actually renders both checker tones");
    assert_plane_matches_ok(&mut app, id, shown);
}

#[test]
fn a_large_styled_source_previews_at_full_size() {
    let mut app = proxy_fixture(1000);
    run(&mut app, "layer.new.layer", json!({"name": "Styled"}));
    run(&mut app, "layer.layerStyle.stroke", json!({"size": 8, "color": "#000000", "position": "outside"}));
    let background = app.session.active().unwrap().doc.layers[0].id.0.to_string();
    let id = open(&mut app);
    reduced_preview(&mut app, id, 1, 1, &background);
    reduced_preview(&mut app, id, 2, 1, &background);
    assert!(shown_plane(&mut app).0 > 1);
    reduced_preview(&mut app, id, 1, 1, "merged");
    assert_eq!(shown_plane(&mut app).0, 1, "a source that cannot be reduced still previews");
    reduced_preview(&mut app, id, 1, 1, &background);
    assert!(shown_plane(&mut app).0 > 1, "a source that can be reduced uses the proxy again");
}

#[test]
fn native_shape_transparency_previews_the_far_edge_only_at_a_faithful_scale() {
    let mut app = proxy_fixture(64);
    app.session.set_active(0);
    let raster = run(&mut app, "layer.new.layer", json!({"name": "Raster control"}))["layer"].as_u64().unwrap();
    let shape = run(&mut app, "shape.create", json!({"kind": "rect", "rect": [46, 44, 10, 10], "fill": "#ff0000"}));
    let shape = photocraft_doc::LayerId(shape["layer"].as_u64().unwrap());
    let white = app.session.documents()[1].doc.layers[0].id.0.to_string();
    app.session.set_active(1);
    let id = open(&mut app);
    reduced_preview(&mut app, id, 2, 1, &white);
    set(&mut app, id, "blending", json!("multiply")).unwrap();

    for layer in [raster, shape.0] {
        reduced_preview(&mut app, id, 1, 0, &layer.to_string());
        set(&mut app, id, "source1Channel", json!("transparency")).unwrap();
        assert!(shown_plane(&mut app).0 > 1, "raster and cached shapes can reduce");
    }
    app.session.set_active(0);
    app.session
        .edit("Drop shape cache", |doc, _| {
            let photocraft_doc::LayerContent::Shape(shape) = &mut doc.layer_mut(shape).unwrap().content else {
                return Err(photocraft_engine::EngineError::Other("fixture did not create a shape".into()));
            };
            assert!(shape.cache.take().is_some());
            Ok(())
        })
        .unwrap();
    app.session.set_active(1);

    let (k, shown) = shown_plane(&mut app);
    assert_eq!(k, 1);
    assert!(shown[49 * 64 + 51] > shown[10 * 64 + 10], "native alpha stays at the shape's far-edge coordinates");
    assert_plane_matches_ok(&mut app, id, shown);
}

#[test]
fn cmyk_adjustment_offers_only_readable_sources_and_the_default_previews_and_applies() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    run(&mut app, "file.new", json!({"width":16,"height":12,"mode":"cmyk","background":"white"}));
    let background = app.session.active().unwrap().active_layer.unwrap();
    run(&mut app, "layer.newAdjustmentLayer.invert", json!({}));
    let adjustment = app.session.active().unwrap().active_layer.unwrap();
    assert_ne!(adjustment, background);
    app.sync_views();

    let (rows, initial) = channel_form(&app, CALC).unwrap();
    assert_eq!(initial.text("source2Layer"), Some(adjustment.0.to_string().as_str()));
    assert_eq!(initial.text("source2Channel"), Some("mask"));
    let merged = labels(&rows, "source1Channel");
    let adjustment_channels = labels(&rows, "source2Channel");
    for name in ["CMYK", "Cyan", "Magenta", "Yellow", "Black"] {
        assert!(merged.contains(&name), "Merged still offers {name}");
        assert!(!adjustment_channels.contains(&name), "adjustment must not offer {name}");
    }

    let id = open(&mut app);
    assert!(set(&mut app, id, "source2Channel", json!("Cyan")).is_err());
    set(&mut app, id, "source2Layer", json!(background.0.to_string())).unwrap();
    set(&mut app, id, "source2Channel", json!("Cyan")).unwrap();
    set(&mut app, id, "source2Layer", json!(adjustment.0.to_string())).unwrap();
    assert_eq!(fields(&app, id)["source2Channel"], "mask");

    let ctx = app.ctx().clone();
    crate::canvas::ensure_filter_preview(&mut app, 0, &ctx).expect("the readable default produces a preview");
    let result = app.filter_preview.as_ref().unwrap().result.as_ref().unwrap();
    let shown: Vec<f32> = photocraft_compose::flatten(result).px.iter().map(|pixel| pixel[0]).collect();
    let channel_count = app.session.active().unwrap().doc.channels.len();
    crate::dialogs::confirm(&mut app, &ctx, id).expect("OK accepts the same default");
    let doc = &app.session.active().unwrap().doc;
    assert_eq!(doc.channels.len(), channel_count + 1);
    let saved = doc.channels.last().unwrap().surface.read_region(doc.bounds());
    assert_eq!(shown.len(), saved.len());
    assert!(shown.iter().zip(&saved).all(|(shown, saved)| (shown - saved).abs() <= 1.0 / 255.0));
}

#[test]
fn a_layer_without_pixels_starts_at_its_own_plane_and_not_at_an_alpha_channel() {
    for mode in ["rgb", "cmyk"] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        run(&mut app, "file.new", json!({"width": 16, "height": 12, "mode": mode, "background": "white"}));
        run(&mut app, "select.rect", json!({"x": 0, "y": 0, "width": 8, "height": 12}));
        run(&mut app, "select.saveSelection", json!({"name": "Alpha 1"}));
        run(&mut app, "select.deselect", json!({}));
        run(&mut app, "layer.newAdjustmentLayer.invert", json!({}));
        app.sync_views();
        let (rows, initial) = channel_form(&app, CALC).unwrap();
        assert!(labels(&rows, "source2Channel").contains(&"Alpha 1"), "{mode}: the alpha channel stays selectable");
        assert!(matches!(initial.text("source2Channel"), Some("mask" | "transparency")), "{mode}: {:?}", initial.text("source2Channel"));
    }
}

/// OK with the untouched sources, then the same command reading Merged for the sources in `merged`.
fn default_and_merged_results(app: &mut PhotocraftApp, merged: &[&str]) -> [Vec<f32>; 2] {
    let id = open(app);
    let values = fields(app, id);
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
    let last = |app: &PhotocraftApp| {
        let doc = &app.session.active().unwrap().doc;
        doc.channels.last().unwrap().surface.read_region(doc.bounds())
    };
    let shown = last(app);
    // The result channel would be one more ink of a Multichannel picture.
    run(app, "edit.undo", json!({}));
    let source = |n: &str| {
        let layer = values[format!("source{n}Layer")].as_str().unwrap();
        let layer = if merged.contains(&n) { json!("merged") } else { json!(layer.parse::<u64>().unwrap()) };
        json!({"layer": layer, "channel": values[format!("source{n}Channel")]})
    };
    run(app, CALC, json!({"source1": source("1"), "source2": source("2"), "blending": values["blending"]}));
    [shown, last(app)]
}

#[test]
fn a_converted_multichannel_document_reads_its_inks_by_default() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    run(&mut app, "file.new", json!({"width": 16, "height": 12, "background": "#c0a080"}));
    run(&mut app, "image.mode.multichannel", json!({}));
    app.sync_views();
    let (rows, initial) = channel_form(&app, CALC).unwrap();
    for source in ["source1Layer", "source2Layer"] {
        assert_eq!(labels(&rows, source), ["Merged"], "the empty Background row is no source");
        assert_eq!(initial.text(source), Some("merged"));
    }
    let [shown, merged] = default_and_merged_results(&mut app, &["1", "2"]);
    assert_eq!(shown, merged);
    assert!(shown.iter().any(|&v| v > 0.0), "the picture is not lost");
}

#[test]
fn a_document_with_only_a_fill_layer_offers_its_merged_picture() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    run(&mut app, "file.new", json!({"width": 16, "height": 12, "background": "white"}));
    let background = app.session.active().unwrap().active_layer.unwrap().0;
    run(&mut app, "layer.newFillLayer.solidColor", json!({"color": "#c08040"}));
    run(&mut app, "layer.delete", json!({"layer": background}));
    app.sync_views();
    assert_eq!(app.session.active().unwrap().doc.walk().len(), 1);
    let (rows, initial) = channel_form(&app, CALC).unwrap();
    for source in ["source1", "source2"] {
        assert_eq!(labels(&rows, &format!("{source}Layer")).first(), Some(&"Merged"));
    }
    assert_eq!(initial.text("source1Layer"), Some("merged"));
    let [shown, merged] = default_and_merged_results(&mut app, &["1"]);
    assert_eq!(shown, merged);
    assert!(shown.iter().any(|&v| v > 0.0), "the fill's colour is read");
}

#[test]
fn ok_keeps_the_chosen_documents_and_layers_for_the_next_opening() {
    let mut app = documents();
    let id = open(&mut app);
    let layer = app.session.documents()[3].doc.layers[0].id.0.to_string();
    for (key, value) in [("source2Document", json!("3")), ("source2Layer", json!(layer)), ("source2Channel", json!("Green")), ("source2Invert", json!(true))] {
        set(&mut app, id, key, value).unwrap();
    }
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();

    // The kept source is the document, wherever its tab is now.
    app.session.move_document(3, 0).unwrap();
    let id = open(&mut app);
    let shown = fields(&app, id);
    assert_eq!(
        [&shown["source2Document"], &shown["source2Layer"], &shown["source2Channel"], &shown["source2Invert"]],
        [&json!("0"), &json!(layer), &json!("Green"), &json!(true)]
    );
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();

    // Without its document the whole source starts over, instead of applying Green and Invert to another one.
    let target = app.session.active_tracked().unwrap().source();
    app.session.close(0).unwrap();
    let index = app.session.documents().iter().position(|doc| doc.source() == target).unwrap();
    app.session.set_active(index);
    let id = open(&mut app);
    let shown = fields(&app, id);
    assert_eq!(shown["source2Document"], json!(index.to_string()));
    assert_eq!((&shown["source2Channel"], &shown["source2Invert"]), (&json!("Red"), &json!(false)));
}
