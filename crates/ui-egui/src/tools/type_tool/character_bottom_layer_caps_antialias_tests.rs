//! #25368: bottom-layer display is independent of the active layer and edit intent.

use super::super::options_bar::options_bar_mixed_alignment_tests::{character, fixture, select};
use super::super::values;
use super::{CharacterMenuCommand as C, Shown};
use crate::app::framework::BuildApp;
use craft::text::ui::{character::Caps, type_options::TextAntiAlias};
use photocraft_doc::text::Caps as DocCaps;

#[test]
fn caps_display_uses_bottom_but_mixed_click_sets_all_caps() {
    for reverse in [false, true] {
        let (mut app, ids) = fixture();
        let order = if reverse { [ids[1], ids[0]] } else { [ids[0], ids[1]] };
        select(&mut app, &order);
        assert!(!Shown::of(&app).checked(C::AllCaps));
        select(&mut app, &[ids[2], ids[1]]);
        assert!(Shown::of(&app).checked(C::AllCaps));
        assert_eq!(values::character_values_and_roman(&app).0.caps, Some(Caps::AllCaps));
        let before = app.session.active().unwrap().history.past_len();
        let ctx = app.ctx().clone();
        super::run(&mut app, &ctx, C::AllCaps).unwrap();
        assert_eq!(app.session.active().unwrap().history.past_len(), before + 1);
        assert!([ids[1], ids[2]].iter().all(|&id| character(&app, id).caps == DocCaps::AllCaps));
    }
}

#[test]
fn antialias_uses_bottom_and_choice_applies_to_all_selected_layers() {
    for (indices, method) in
        [(vec![2, 1, 0], TextAntiAlias::Strong), (vec![0, 1, 2], TextAntiAlias::Strong), (vec![2, 1], TextAntiAlias::Crisp), (vec![1, 2], TextAntiAlias::Crisp)]
    {
        let (mut app, ids) = fixture();
        select(&mut app, &indices.iter().map(|&i| ids[i]).collect::<Vec<_>>());
        assert_eq!(values::anti_alias(&app), Some(method));
        let before = app.session.active().unwrap().history.past_len();
        let params = super::super::defaults::formatting_params(&app).unwrap();
        app.run("type.antiAlias.smooth", params).unwrap();
        assert_eq!(app.session.active().unwrap().history.past_len(), before + 1);
        assert_eq!(values::anti_alias(&app), Some(TextAntiAlias::Smooth));
    }
}

#[test]
fn character_panel_mixed_caps_click_sets_all_and_preserves_small_caps_fold() {
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    let (mut app, ids) = fixture();
    app.run("type.setStyle", serde_json::json!({"layer": ids[0].0, "caps": "allCaps"})).unwrap();
    app.run("type.setStyle", serde_json::json!({"layer": ids[1].0, "caps": "normal"})).unwrap();
    select(&mut app, &[ids[1], ids[0]]);
    let ctx = app.ctx().clone();
    let before = app.session.active().unwrap().history.past_len();
    let mut h = Harness::builder()
        .with_context(ctx)
        .with_size(egui::vec2(1300.0, 1000.0))
        .build_app(|ui, app| super::super::panel::character_panel(app, ui, false), app);
    h.run_steps(4);
    h.get_by_label("All Caps").click();
    h.run_steps(4);
    assert!(ids[..2].iter().all(|&id| character(h.state(), id).caps == DocCaps::AllCaps));
    assert_eq!(h.state().session.active().unwrap().history.past_len(), before + 1);

    let app = h.state_mut();
    app.run("type.setStyle", serde_json::json!({"layer": ids[0].0, "caps": "smallCaps"})).unwrap();
    app.run("type.setStyle", serde_json::json!({"layer": ids[1].0, "caps": "normal"})).unwrap();
    assert_eq!(values::character_values(app).caps, None, "Small Caps retains the folded state");
}

#[test]
fn later_normal_run_makes_all_caps_mixed_in_the_character_panel_and_menu() {
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};
    use serde_json::json;

    let (mut app, ids) = fixture();
    // Both selected layers begin All Caps. Only a later run in the bottom layer differs.
    app.run("type.setStyle", json!({"layer": ids[2].0, "caps": "allCaps"})).unwrap();
    app.run("type.setStyle", json!({"layer": ids[2].0, "range": [1, 2], "caps": "normal"})).unwrap();
    select(&mut app, &[ids[2], ids[1]]);
    assert_eq!(values::layer_caps(&app), Some((Caps::AllCaps, true)));
    assert_eq!(values::character_values(&app).caps, Some(Caps::AllCaps));
    assert!(Shown::of(&app).checked(C::AllCaps));

    let ctx = app.ctx().clone();
    let mut h = Harness::builder()
        .with_context(ctx)
        .with_size(egui::vec2(1300.0, 1000.0))
        .build_app(|ui, app| super::super::panel::character_panel(app, ui, false), app);
    h.run_steps(4);
    h.get_by_label("All Caps").click();
    h.run_steps(4);
    assert_eq!(values::layer_caps(h.state()), Some((Caps::AllCaps, false)));

    let app = h.state_mut();
    app.run("type.setStyle", json!({"layer": ids[2].0, "range": [1, 2], "caps": "normal"})).unwrap();
    let ctx = app.ctx().clone();
    super::run(app, &ctx, C::AllCaps).unwrap();
    assert_eq!(values::layer_caps(app), Some((Caps::AllCaps, false)));
}

#[test]
fn chosen_antialias_uses_the_type_bar_event_path() {
    use craft::behavior::{EditEvent, Mixed};
    use craft::text::ui::type_bar::TypeBarChange;

    let (mut app, ids) = fixture();
    select(&mut app, &[ids[2], ids[1]]);
    let before = app.session.active().unwrap().history.past_len();
    let event =
        EditEvent::set(Mixed::Same(TypeBarChange::AntiAlias(TextAntiAlias::Crisp)), TypeBarChange::AntiAlias(TextAntiAlias::Smooth), "Anti-alias".into(), None);
    values::apply_bar(&mut app, &event);
    assert_eq!(app.session.active().unwrap().history.past_len(), before + 1);
    assert_eq!(values::anti_alias(&app), Some(TextAntiAlias::Smooth));
    select(&mut app, &[ids[2]]);
    assert_eq!(values::anti_alias(&app), Some(TextAntiAlias::Smooth));
}
