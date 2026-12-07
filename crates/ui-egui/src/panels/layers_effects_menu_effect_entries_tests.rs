//! #18488: the effects menu (a layer's `fx` badge, its Effects row and each effect row) starts with Disable Layer
//! Effects (Enable Layer Effects while they are off), lists the ten effects after Blending Options… with a tick on the
//! ones the layer has, and opens the same way from the `fx` badge as from the Effects row.

use craft::layers::ui::panel::{LayersEvent, MenuTarget};
use craft::layers::ui::tree::LayerRowKey;
use craft::ui::contract::Entry;
use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerId;
use photocraft_engine::Session;
use serde_json::json;

use crate::PhotocraftApp;
use crate::layers_panel_nodes::{click, layer_id, name_point};
use crate::panels::layers_events::apply_layers_events;
use crate::panels::layers_tree::{EFFECTS_TOGGLE, PhotoLayers, row_menu};

/// The ten effect entries in the reference's order.
const EFFECTS: [&str; 10] =
    ["bevelEmboss", "stroke", "innerShadow", "innerGlow", "satin", "colorOverlay", "gradientOverlay", "patternOverlay", "outerGlow", "dropShadow"];

/// A 60 x 40 document with "Plain" and "Styled" over the Background; "Styled" carries a Stroke and a Drop Shadow.
fn styled_session() -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 60, "height": 40, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Plain"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Styled"})).unwrap();
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 10})).unwrap();
    s.execute("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s.execute("layer.layerStyle.stroke", json!({"size": 2})).unwrap();
    s.execute("layer.layerStyle.dropShadow", json!({"size": 2})).unwrap();
    s
}

fn styled() -> (Box<PhotocraftApp>, LayerId, LayerId) {
    let app = PhotocraftApp::new(styled_session(), crate::Services::default());
    let (plain, styled) = (layer_id(&app, "Plain"), layer_id(&app, "Styled"));
    (app, plain, styled)
}

fn menu_at(app: &PhotocraftApp, target: &MenuTarget<LayerId>) -> Vec<Entry<String>> {
    let st = app.session.active().unwrap();
    let tree = PhotoLayers::new(app, st, &Default::default(), false, None);
    row_menu(app, &tree, target)
}

fn effects_row(id: LayerId) -> MenuTarget<LayerId> {
    MenuTarget::new(Some(LayerRowKey::Effects(id, None)))
}

fn badge(id: LayerId) -> MenuTarget<LayerId> {
    let mut target = MenuTarget::new(Some(LayerRowKey::Layer(id)));
    target.on_effects_badge = true;
    target
}

fn values(menu: &[Entry<String>]) -> Vec<String> {
    menu.iter().map(|e| e.value().cloned().unwrap_or_else(|| "―".into())).collect()
}

fn effects_on(app: &PhotocraftApp, id: LayerId) -> bool {
    app.session.active().unwrap().doc.layer(id).unwrap().effects.enabled
}

/// The toggle, Blending Options…, then the ten effects in order, then the layer style entries as before.
#[test]
fn the_effects_menu_lists_the_toggle_and_the_ten_effects_after_blending_options() {
    let (app, _, styled) = styled();
    let menu = menu_at(&app, &effects_row(styled));
    let got = values(&menu);
    assert_eq!(got[0], EFFECTS_TOGGLE);
    assert_eq!(menu[0].label().as_str(), "Disable Layer Effects");
    assert_eq!(got[1], "―");
    assert_eq!(got[2], "layer.layerStyle.blendingOptions");
    assert_eq!(got[3], "―");
    let effects: Vec<String> = EFFECTS.iter().map(|k| format!("layer.layerStyle.{k}")).collect();
    assert_eq!(got[4..14], effects[..], "the ten effects follow Blending Options… in order");
    assert_eq!(got[14], "―");
    assert!(got[15..].contains(&"layer.layerStyle.copyLayerStyle".to_string()), "the layer style entries stay after them");
}

/// The effects the layer has are ticked; the others are not.
#[test]
fn the_effects_the_layer_has_are_ticked() {
    let (app, _, styled) = styled();
    for target in [effects_row(styled), MenuTarget::new(Some(LayerRowKey::Effects(styled, Some(0)))), badge(styled)] {
        let menu = menu_at(&app, &target);
        for kind in EFFECTS {
            let entry = menu.iter().find(|e| e.value().is_some_and(|v| *v == format!("layer.layerStyle.{kind}"))).expect("listed");
            let has = matches!(kind, "stroke" | "dropShadow");
            assert_eq!(entry.is_checked(), has, "{kind}");
        }
    }
}

/// The `fx` badge opens the Effects row's menu; the rest of the row keeps the layer menu.
#[test]
fn the_fx_badge_opens_the_effects_rows_menu() {
    let (app, _, styled) = styled();
    assert_eq!(values(&menu_at(&app, &badge(styled))), values(&menu_at(&app, &effects_row(styled))));
    let row = values(&menu_at(&app, &MenuTarget::new(Some(LayerRowKey::Layer(styled)))));
    assert!(!row.contains(&EFFECTS_TOGGLE.to_string()), "the name area keeps the layer menu");
}

/// Disable Layer Effects turns the clicked layer's effects off in one history step, also when another layer is active;
/// the entry then reads Enable Layer Effects and turns them back on.
#[test]
fn the_toggle_turns_the_clicked_layers_effects_off_and_on_in_one_step_each() {
    let (mut app, plain, styled) = styled();
    let ctx = app.ctx().clone();
    app.run("layer.select", json!({"layer": plain.0, "mode": "replace"})).unwrap();
    let steps = app.session.active().unwrap().history.past_len();
    apply_layers_events(&mut app, &ctx, vec![LayersEvent::menu(effects_row(styled), EFFECTS_TOGGLE.to_string())]);
    assert!(!effects_on(&app, styled), "the clicked layer's effects are off");
    assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1, "one history step");
    assert_eq!(menu_at(&app, &effects_row(styled))[0].label().as_str(), "Enable Layer Effects");

    apply_layers_events(&mut app, &ctx, vec![LayersEvent::menu(badge(styled), EFFECTS_TOGGLE.to_string())]);
    assert!(effects_on(&app, styled), "Enable Layer Effects turns them back on");
    assert_eq!(app.session.active().unwrap().history.past_len(), steps + 2);
}

/// An effect entry opens Layer Style on the clicked layer.
#[test]
fn an_effect_entry_opens_layer_style_on_the_layer() {
    let (mut app, _, styled) = styled();
    let ctx = app.ctx().clone();
    apply_layers_events(&mut app, &ctx, vec![LayersEvent::menu(effects_row(styled), "layer.layerStyle.innerGlow".to_string())]);
    assert_eq!(crate::layer_style::open_layer(&app), Some(styled));
}

/// From the `fx` badge or the Effects row of a layer that is not active, an effect entry and Blending Options… open Layer
/// Style on the clicked layer, not on the active one.
#[test]
fn effect_entries_open_layer_style_on_the_clicked_layer_when_another_is_active() {
    for command in ["layer.layerStyle.innerGlow", "layer.layerStyle.blendingOptions"] {
        for target in [badge, effects_row] {
            let (mut app, plain, styled) = styled();
            let ctx = app.ctx().clone();
            app.run("layer.select", json!({"layer": styled.0, "mode": "replace"})).unwrap();
            app.run("layer.select", json!({"layer": plain.0, "mode": "toggle"})).unwrap();
            assert_eq!(app.session.active().unwrap().active_layer, Some(plain), "the other layer is active");
            apply_layers_events(&mut app, &ctx, vec![LayersEvent::menu(target(styled), command.to_string())]);
            assert_eq!(crate::layer_style::open_layer(&app), Some(styled), "{command}: the clicked layer");
        }
    }
}

type H = Harness<'static, Box<PhotocraftApp>>;

fn harness() -> H {
    let s = styled_session();
    let mut h = Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default())
    });
    let ctx = h.ctx.clone();
    let (r, _) = crate::control::ControlRequest::new("ui.set", json!({"dock": {"collapsed": ["color", "properties", "history", "navigator"]}}));
    crate::control::handle(h.state_mut(), &ctx, &r);
    h.run_steps(8);
    h
}

fn right_click(h: &mut H, at: Pos2) {
    h.event(Event::PointerMoved(at));
    h.step();
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
    h.run_steps(3);
}

fn menu_item(h: &H, label: &str) -> Option<Pos2> {
    [Role::MenuItem, Role::MenuItemCheckBox]
        .into_iter()
        .flat_map(|role| h.query_all_by_role(role))
        .find(|node| node.accesskit_node().label().as_deref() == Some(label))
        .map(|node| node.rect().center())
}

/// In the panel: a right-click on the `fx` badge opens the effects menu, and its first entry turns the effects off.
#[test]
fn a_right_click_on_the_fx_badge_opens_the_effects_menu_in_the_panel() {
    let mut h = harness();
    let node = h.get_by_role_and_label(Role::TreeItem, "Styled").accesskit_node().locate().0;
    let fx = craft::layers::testing::fx_badge_rect(&h.ctx, node).expect("the styled row shows its fx badge");
    right_click(&mut h, fx.center());
    let toggle = menu_item(&h, "Disable Layer Effects").expect("the fx badge's menu starts with Disable Layer Effects");
    assert!(menu_item(&h, "Drop Shadow…").is_some(), "the effects are listed");
    click(&mut h, toggle, Modifiers::NONE);
    h.run_steps(3);
    let styled = layer_id(h.state(), "Styled");
    assert!(!effects_on(h.state(), styled), "the pick turned the layer's effects off");

    // The name area still opens the layer menu.
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    let at = name_point(&h, "Plain");
    right_click(&mut h, at);
    assert!(menu_item(&h, "Enable Layer Effects").is_none() && menu_item(&h, "Disable Layer Effects").is_none());
}
