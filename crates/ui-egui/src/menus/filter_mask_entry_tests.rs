//! Layer › Smart Filter lists Add Filter Mask or Delete Filter Mask in one slot (#30607).

use serde_json::json;

use super::*;

const ADD: &str = "layer.smartFilter.addFilterMask";
const DELETE: &str = "layer.smartFilter.deleteFilterMask";

/// The slot's entry as (id, enabled).
fn slot(app: &PhotocraftApp) -> (String, bool) {
    let rows = menu_rows(app);
    let mut entries = rows.iter().filter(|r| r.path == ["Layer", "Smart Filter"] && r.command.id.ends_with("FilterMask") && !r.command.id.contains("disable"));
    let entry = entries.next().expect("the slot has an entry");
    assert!(entries.next().is_none(), "and only one");
    (entry.command.id.clone(), entry.enabled)
}

fn choose(app: &mut PhotocraftApp, id: &str) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, json!({})).unwrap();
}

#[test]
fn the_slot_follows_the_filter_mask_and_a_new_mask_is_the_edit_target() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 24})).unwrap();
    app.sync_views();
    assert_eq!(slot(&app), (DELETE.into(), false), "no smart object");

    app.run("layer.newFillLayer.solidColor", json!({"color": "#ff0000"})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    assert_eq!(slot(&app), (DELETE.into(), false), "no smart filters");
    app.run("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    assert_eq!(slot(&app), (DELETE.into(), true), "the first filter brings a white mask");
    choose(&mut app, DELETE);
    assert_eq!(slot(&app), (ADD.into(), true));

    let holds = holdings(&app);
    choose(&mut app, ADD);
    assert_eq!(slot(&app), (DELETE.into(), true));
    assert_ne!(holdings(&app), holds, "the title bar learns that the entry changed");
    assert!(app.filter_mask_targeted());
    assert_eq!(crate::canvas::paint_target(&app), json!("filterMask"));

    choose(&mut app, DELETE);
    assert_eq!(slot(&app), (ADD.into(), true));
}

/// A 32 × 24 document whose active layer is a blurred smart object without a filter mask: the white
/// mask the first filter brings is deleted.
fn unmasked() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 24})).unwrap();
    app.run("layer.newFillLayer.solidColor", json!({"color": "#ff0000"})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    app.run(DELETE, json!({})).unwrap();
    assert_eq!(slot(&app), (ADD.into(), true), "the smart object has no filter mask");
    app
}

/// A colour or alpha channel targeted in the Channels panel gives way to the new mask.
#[test]
fn a_new_mask_takes_over_from_a_targeted_channel() {
    for channel in ["red", "Alpha 1"] {
        let mut app = unmasked();
        app.run("channel.new", json!({})).unwrap();
        app.run("channel.target", json!({"channel": channel})).unwrap();
        let steps = app.session.active().unwrap().history.past_len();
        choose(&mut app, ADD);
        assert!(app.filter_mask_targeted(), "{channel}");
        let st = app.session.active().unwrap();
        assert_eq!(st.channel_view.visible_colors(3), 3, "{channel}: the picture is shown again");
        assert_eq!(st.history.past_len(), steps + 1, "{channel}");
    }
}

#[test]
fn a_step_of_an_action_targets_the_new_mask_too() {
    use craft::automation::actions::{Action, ActionStep};
    use photocraft_engine::actions_cmds::ActionsExt as _;
    let mut app = unmasked();
    app.session.actions_mut().list.push(Action::new("Mask", vec![ActionStep::new(ADD, json!({}))])).unwrap();
    let played = app.run("actions.play", json!({"action": "Mask"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    assert!(app.filter_mask_targeted());
}

/// With background jobs the mask is the target only once the edit has landed, and not after a cancel.
#[test]
fn a_background_job_targets_the_mask_when_it_lands() {
    let mut app = unmasked();
    app.background_jobs = true;

    let started = app.run(ADD, json!({})).unwrap();
    assert!(!app.filter_mask_targeted(), "{started}");
    crate::jobs_ui::try_cancel(&mut app, crate::jobs_ui::pending_job(&started).unwrap()).unwrap();
    finish_jobs(&mut app);
    assert!(!app.filter_mask_targeted());
    assert_eq!(slot(&app), (ADD.into(), true));

    app.run(ADD, json!({})).unwrap();
    finish_jobs(&mut app);
    assert!(app.filter_mask_targeted());
    assert_eq!(slot(&app), (DELETE.into(), true));
}

fn finish_jobs(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while app.session.active_job().is_some() {
        assert!(std::time::Instant::now() < deadline, "the job never ended");
        std::thread::sleep(std::time::Duration::from_millis(5));
        crate::jobs_ui::tick(app, &ctx);
    }
    crate::jobs_ui::tick(app, &ctx);
}
