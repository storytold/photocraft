use craft::behavior::dock::Action;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

fn properties() -> AppHarness {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut session = photocraft_engine::Session::new();
        session.execute("file.new", json!({"width": 96, "height": 64})).unwrap();
        session.execute("layer.newAdjustmentLayer.vibrance", json!({})).unwrap();
        let layer = session.active().unwrap().active_layer.unwrap();
        session.execute("layer.setAdjustment", json!({"layer": layer.0, "vibrance": 50, "saturation": -21})).unwrap();
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), session, crate::Services::default());
        crate::panel_docking::apply(&mut app, vec![Action::resize_group("properties".to_owned(), Some(560.0))]).unwrap();
        app
    });
    h.run_steps(8);
    h
}

fn committed(h: &AppHarness) -> serde_json::Value {
    let state = h.state().session.active().unwrap();
    let layer = state.doc.layer(state.active_layer.unwrap()).unwrap();
    let photocraft_doc::LayerContent::Adjustment(adjustment) = &layer.content else { panic!("expected a Vibrance layer") };
    photocraft_engine::adjust_params::to_params(adjustment)
}

fn history(h: &AppHarness) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn key(h: &mut AppHarness, key: Key, modifiers: Modifiers) {
    h.key_press_modifiers(modifiers, key);
    h.run_steps(3);
}

fn type_text(h: &mut AppHarness, text: &str) {
    h.event(Event::Text(text.into()));
    h.run_steps(3);
}

fn select(h: &mut AppHarness, label: &str) {
    h.get_by_role_and_label(Role::SpinButton, label).click();
    h.run_steps(3);
    key(h, Key::A, Modifiers::COMMAND);
}

#[test]
fn typing_previews_the_layer_and_slider_then_escape_discards_the_edit() {
    let mut h = properties();
    let before = history(&h);
    select(&mut h, "Vibrance");
    for (text, expected) in [("1", 1.0), ("e", 1.0), ("2", 100.0)] {
        type_text(&mut h, text);
        assert_eq!(h.state().live_adjust.as_ref().map(|(_, params)| params["vibrance"].clone()), Some(json!(expected)));
        assert_eq!(h.get_by_role_and_label(Role::Slider, "Vibrance").accesskit_node().numeric_value(), Some(expected));
        assert_eq!(committed(&h)["vibrance"], 50.0);
    }
    for button in [Key::PageUp, Key::PageDown] {
        key(&mut h, button, Modifiers::NONE);
        assert_eq!(h.state().live_adjust.as_ref().map(|(_, params)| params["vibrance"].clone()), Some(json!(100.0)));
        assert_eq!(history(&h), before);
    }
    key(&mut h, Key::Escape, Modifiers::NONE);
    assert!(h.state().live_adjust.is_none());
    assert_eq!(committed(&h)["vibrance"], 50.0);
    assert_eq!(h.get_by_role_and_label(Role::Slider, "Vibrance").accesskit_node().numeric_value(), Some(50.0));
    assert_eq!(history(&h), before);
}

#[test]
fn tab_commits_and_selects_saturation_then_enter_commits_and_leaves() {
    let mut h = properties();
    let state = h.state().session.active().unwrap();
    let layer_id = state.active_layer.unwrap();
    let opacity = state.doc.layer(layer_id).unwrap().opacity;
    select(&mut h, "Vibrance");
    type_text(&mut h, "+9");
    key(&mut h, Key::Tab, Modifiers::NONE);
    assert_eq!(committed(&h)["vibrance"], 9.0);
    assert!(h.get_by_role_and_label(Role::SpinButton, "Saturation").accesskit_node().is_focused());
    h.key_press(Key::Num3);
    type_text(&mut h, "3");
    assert_eq!(h.state().live_adjust.as_ref().map(|(_, params)| params["saturation"].clone()), Some(json!(3.0)));
    key(&mut h, Key::Enter, Modifiers::NONE);
    assert_eq!(committed(&h)["saturation"], 3.0);
    assert!(h.state().live_adjust.is_none());
    assert!(!h.get_by_role_and_label(Role::SpinButton, "Saturation").accesskit_node().is_focused());
    assert_eq!(h.state().session.active().unwrap().doc.layer(layer_id).unwrap().opacity, opacity);
}

#[test]
fn page_keys_leave_focused_values_alone() {
    let mut h = properties();
    let before = history(&h);
    for (field, param, value) in [("Vibrance", "vibrance", 50.0), ("Saturation", "saturation", -21.0)] {
        select(&mut h, field);
        for button in [Key::PageUp, Key::PageDown] {
            key(&mut h, button, Modifiers::NONE);
            assert_eq!(committed(&h)[param], value, "{field}, {button:?}");
        }
    }
    assert_eq!(history(&h), before);
}

#[test]
fn comma_locale_rounds_halves_away_from_zero_in_properties() {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;

    use craft::host::{AppInfo, Host};
    use craft::i18n::{Digits, I18n, Region};
    use craft::ui::contract::Role as CraftRole;
    use craft::ui::testing::Fixture;

    let app = Rc::new(RefCell::new(PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default())));
    app.borrow_mut().run("file.new", json!({"width": 96, "height": 64})).unwrap();
    app.borrow_mut().run("layer.newAdjustmentLayer.vibrance", json!({})).unwrap();
    let id = app.borrow().session.active().unwrap().active_layer.unwrap();
    let (i18n, _) = I18n::new(&[], &["en"]);
    i18n.set_region(&Region::from_tag("de-DE"), Digits::Latin);
    let host = Host::builder(AppInfo { id: "vibrance-input-test", name: "PhotoCraft", version: "0" }).i18n(Arc::new(i18n)).build();
    let shown = Rc::clone(&app);
    let mut fixture = Fixture::new(move |ui| {
        let mut app = shown.borrow_mut();
        let state = app.session.active().unwrap();
        let photocraft_doc::LayerContent::Adjustment(adjustment) = state.doc.layer(id).unwrap().content.clone() else {
            panic!("expected a Vibrance layer");
        };
        super::layer_editor(&mut app, ui, id, &adjustment);
    });
    fixture.host(Arc::new(host)).room(vec2(480.0, 440.0)).settle();

    for (text, expected) in [("-0,5", -1.0), ("0,5", 1.0), ("12,5", 13.0), ("1,25e1", 13.0), ("50%", 50.0), ("999", 100.0)] {
        let field = fixture
            .by_role(CraftRole::SPIN_BUTTON)
            .into_iter()
            .find(|field| fixture.tree().name_of(field.node).is_some_and(|name| name.trim_end_matches(':') == "Saturation"))
            .unwrap();
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(text).settle();
        assert_eq!(app.borrow().live_adjust.as_ref().map(|(_, params)| params["saturation"].clone()), Some(json!(expected)), "{text}");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        let app = app.borrow();
        let state = app.session.active().unwrap();
        let photocraft_doc::LayerContent::Adjustment(adjustment) = &state.doc.layer(id).unwrap().content else {
            panic!("expected a Vibrance layer");
        };
        assert_eq!(photocraft_engine::adjust_params::to_params(adjustment)["saturation"], expected, "{text}");
    }
}
