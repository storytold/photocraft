//! #32445: Wave dialog layout, labels, unitless Min/Max pairs, and radio groups for Type and Undefined Areas.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::ParamKind;
use egui::accesskit::{Role, Toggled};
use egui::{Event, Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::dialogs::filter_dialog::command_params;
use crate::new_layer_ui::testing::{fields, set, top};

type H = Harness<'static, Box<PhotocraftApp>>;

const WAVE: &str = "filter.distort.wave";

fn harness(prepare: impl FnOnce(&mut PhotocraftApp) + 'static) -> (H, DialogId) {
    let mut h = Harness::builder().with_size(vec2(1600.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.use_en_us_number_region();
        app.run("file.new", json!({"width": 128, "height": 128, "background": "white"})).unwrap();
        prepare(&mut app);
        app
    });
    h.run_steps(3);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, WAVE, json!({})).unwrap();
    let id = top(h.state());
    h.run_steps(4);
    (h, id)
}

fn collect_descendant_spinbuttons(node: &egui_kittest::Node<'_>, out: &mut Vec<(String, String, egui::Rect)>) {
    if node.accesskit_node().role() == Role::SpinButton {
        let label = node.accesskit_node().label().unwrap_or_default().trim_end_matches(':').to_owned();
        let value = node.accesskit_node().value().unwrap_or_default();
        out.push((label, value, node.rect()));
    }
    for child in node.children() {
        collect_descendant_spinbuttons(&child, out);
    }
}

#[test]
fn wave_dialog_shows_grouped_pairs_unitless_numbers_and_radio_groups() {
    let (mut h, id) = harness(|_| {});

    let gens = h.get_by_role_and_label(Role::SpinButton, "Number of Generators");
    let gens_val = gens.accesskit_node().value().unwrap_or_default();
    assert_eq!(gens_val.trim(), "5", "Number of Generators shows plain integer: {gens_val:?}");
    let gens_top = gens.rect().top();

    let mut pairs = Vec::new();
    for group_name in ["Wavelength", "Amplitude"] {
        let group = h.get_by_role_and_label(Role::Group, group_name);
        let mut spins = Vec::new();
        collect_descendant_spinbuttons(&group, &mut spins);
        assert_eq!(spins.len(), 2, "{group_name} should hold Min. and Max.: {spins:?}");
        spins.sort_by(|a, b| a.2.left().total_cmp(&b.2.left()));
        assert_eq!(spins[0].0, "Min.");
        assert_eq!(spins[1].0, "Max.");
        assert!(!spins[0].1.contains("px") && !spins[1].1.contains("px"), "{group_name} must not show px: {spins:?}");
        assert!((spins[0].2.center().y - spins[1].2.center().y).abs() < 4.0, "{group_name} Min. and Max. must sit side by side: {spins:?}");
        assert!(spins[0].2.right() < spins[1].2.left(), "{group_name} Min. left of Max.: {spins:?}");
        pairs.push((group.rect().top(), spins[0].2.bottom()));
    }
    assert!(gens_top < pairs[0].0 && pairs[0].1 < pairs[1].0, "Order: Number of Generators, Wavelength, Amplitude");

    h.get_by_role_and_label(Role::RadioGroup, "Type");
    h.get_by_role_and_label(Role::RadioGroup, "Undefined Areas");
    let type_btns = ["Sine", "Triangle", "Square"].map(|l| h.get_by_role_and_label(Role::RadioButton, l));
    assert!(
        pairs[1].1 < type_btns[0].rect().top()
            && type_btns[0].rect().top() < type_btns[1].rect().top()
            && type_btns[1].rect().top() < type_btns[2].rect().top()
    );
    assert_eq!(type_btns[0].accesskit_node().toggled(), Some(Toggled::True));

    let area_btns = ["Wrap Around", "Repeat Edge Pixels"].map(|l| h.get_by_role_and_label(Role::RadioButton, l));
    assert!(type_btns[2].rect().bottom() < area_btns[0].rect().top() && area_btns[0].rect().top() < area_btns[1].rect().top());
    assert_eq!(area_btns[0].accesskit_node().toggled(), Some(Toggled::True));

    // Keyboard navigation in radio groups updates dialog values and preserves parameter keys.
    h.get_by_role_and_label(Role::RadioButton, "Sine").focus();
    h.run_steps(2);
    h.key_press(Key::ArrowDown);
    h.run_steps(2);
    h.key_press(Key::Space);
    h.run_steps(3);
    assert_eq!(command_params(WAVE, fields(h.state(), id))["type"], json!("triangle"));

    h.get_by_role_and_label(Role::RadioButton, "Wrap Around").focus();
    h.run_steps(2);
    h.key_press(Key::ArrowDown);
    h.run_steps(2);
    h.key_press(Key::Space);
    h.run_steps(3);
    assert_eq!(command_params(WAVE, fields(h.state(), id))["undefinedAreas"], json!("repeat"));

    // ui.dialog.set (via set_param_field / set) still targets the original parameter keys.
    set(h.state_mut(), id, "wavelengthMin", json!(25)).unwrap();
    assert_eq!(command_params(WAVE, fields(h.state(), id))["wavelengthMin"], json!(25.0));

    // Typing past the limit shows an alert without pixel units.
    let min_wl = {
        let group = h.get_by_role_and_label(Role::Group, "Wavelength");
        let mut spins = Vec::new();
        collect_descendant_spinbuttons(&group, &mut spins);
        spins.sort_by(|a, b| a.2.left().total_cmp(&b.2.left()));
        spins[0].2.center()
    };
    h.event(Event::PointerMoved(min_wl));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: min_wl, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.event(Event::PointerButton { pos: min_wl, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text("1000".into()));
    h.run_steps(1);
    h.key_press(Key::Tab);
    h.run_steps(3);
    let alerts: Vec<String> = h.query_all_by_role(Role::AlertDialog).filter_map(|n| n.accesskit_node().label()).collect();
    let dialogs: Vec<String> = h
        .state()
        .framework
        .dialogs
        .open_dialogs()
        .into_iter()
        .filter_map(|d| d.fields.and_then(|f| f.get("message").and_then(|m| m.as_str().map(str::to_owned))))
        .collect();
    assert!(!dialogs.is_empty() || !alerts.is_empty(), "out of range triggers an alert");
    for text in dialogs.into_iter().chain(alerts) {
        assert!(!text.contains("px"), "range alert must not show px: {text:?}");
    }
}

#[test]
fn wave_smart_filter_opens_with_the_same_layout_and_stored_values() {
    let mut h = Harness::builder().with_size(vec2(1600.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.use_en_us_number_region();
        app.run("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
        app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        app.run(WAVE, json!({"generators": 7, "wavelengthMin": 12, "wavelengthMax": 34, "amplitudeMin": 3, "amplitudeMax": 9, "type": "square", "undefinedAreas": "repeat"})).unwrap();
        app
    });
    h.run_steps(3);
    let app = h.state_mut();
    let state = app.session.active().unwrap();
    let layer = state.active_layer.unwrap();
    let photocraft_doc::LayerContent::Smart(smart) = &state.doc.layer(layer).unwrap().content else { panic!("not a smart object") };
    let smart = smart.clone();
    let ctx = app.ctx().clone();
    crate::smart_ui::open_editor(app, &ctx, layer.0, &smart, 0);
    h.run_steps(4);

    assert_eq!(h.get_by_role_and_label(Role::SpinButton, "Number of Generators").accesskit_node().value().as_deref(), Some("7"));
    let wl = h.get_by_role_and_label(Role::Group, "Wavelength");
    let mut wl_spins = Vec::new();
    collect_descendant_spinbuttons(&wl, &mut wl_spins);
    wl_spins.sort_by(|a, b| a.2.left().total_cmp(&b.2.left()));
    assert_eq!((wl_spins[0].1.trim(), wl_spins[1].1.trim()), ("12", "34"));
    assert_eq!(h.get_by_role_and_label(Role::RadioButton, "Square").accesskit_node().toggled(), Some(Toggled::True));
    assert_eq!(h.get_by_role_and_label(Role::RadioButton, "Repeat Edge Pixels").accesskit_node().toggled(), Some(Toggled::True));
}

#[test]
fn wave_labels_translate_and_proxy_preview_scales_wavelength_and_amplitude() {
    let catalog = "\tNumber of Generators\tNombre de générateurs\n\tWavelength\tLongueur d'onde\n\tAmplitude\tAmplitude F\n\tMin.\tMin FR\n\tMax.\tMax FR\n\tType\tGenre\n\tSine\tSinus\n\tTriangle\tTriangle FR\n\tSquare\tCarré\n\tUndefined Areas\tZones non définies\n\tWrap Around\tBoucler\n\tRepeat Edge Pixels\tRépéter les pixels\n";
    let (labels, options): (Vec<String>, Vec<String>) = crate::i18n::with_language(crate::i18n::fixture_lang("fr", catalog), || {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let spec = photocraft_engine::commands::find(WAVE).unwrap().params;
        let params = crate::dialogs::filter_dialog::params(&mut app, WAVE, spec);
        let labels = params.iter().map(|p| p.label.as_str().to_owned()).collect();
        let options = params
            .iter()
            .filter_map(|p| match &p.kind {
                ParamKind::Radio { options, .. } => Some(options),
                _ => None,
            })
            .flatten()
            .map(|(_, label)| label.as_str().to_owned())
            .collect();
        (labels, options)
    });
    assert!(labels.contains(&"Nombre de générateurs".to_owned()), "{labels:?}");
    assert!(labels.contains(&"Longueur d'onde".to_owned()), "{labels:?}");
    assert!(labels.contains(&"Min FR".to_owned()), "{labels:?}");
    assert!(labels.contains(&"Max FR".to_owned()), "{labels:?}");
    assert!(labels.contains(&"Amplitude F".to_owned()), "{labels:?}");
    assert!(labels.contains(&"Genre".to_owned()), "{labels:?}");
    assert!(labels.contains(&"Zones non définies".to_owned()), "{labels:?}");
    assert_eq!(options, ["Sinus", "Triangle FR", "Carré", "Boucler", "Répéter les pixels"]);

    // Reduced preview still scales wavelengths and amplitudes by proxy factor 4.
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 32, "height": 64})).unwrap();
    app.run("edit.fill", json!({"color": "#000000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    let st = app.session.active().unwrap();
    let scaled_preview = crate::dialogs::filter_dialog::preview_document(
        &st.doc,
        st.active_layer,
        WAVE,
        &json!({"generators": 1, "wavelengthMin": 20, "wavelengthMax": 120, "amplitudeMin": 8, "amplitudeMax": 40, "seed": 7}),
        4,
    )
    .expect("reduced preview");
    let proxy = crate::proxy::proxy_document(&st.doc, 4);
    let expected = crate::dialogs::filter_dialog::preview_document(
        &proxy,
        st.active_layer,
        WAVE,
        &json!({"generators": 1, "wavelengthMin": 5, "wavelengthMax": 30, "amplitudeMin": 2, "amplitudeMax": 10, "seed": 7}),
        1,
    )
    .expect("proxy reference preview");
    assert_eq!(scaled_preview.layers[0].surface().unwrap().read_region(proxy.bounds()), expected.layers[0].surface().unwrap().read_region(proxy.bounds()),);
    let unscaled_reduced = crate::dialogs::filter_dialog::preview_document(
        &st.doc,
        st.active_layer,
        WAVE,
        &json!({"generators": 1, "wavelengthMin": 80, "wavelengthMax": 480, "amplitudeMin": 32, "amplitudeMax": 160, "seed": 7}),
        4,
    )
    .expect("reference preview");
    assert_ne!(
        scaled_preview.layers[0].surface().unwrap().read_region(scaled_preview.bounds()),
        unscaled_reduced.layers[0].surface().unwrap().read_region(unscaled_reduced.bounds()),
    );
}
