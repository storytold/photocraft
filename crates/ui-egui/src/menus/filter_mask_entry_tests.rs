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

/// With background jobs the mask is the target only once the edit has landed, and not after a cancel.
#[test]
fn a_background_job_targets_the_mask_when_it_lands() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 24})).unwrap();
    app.run("layer.newFillLayer.solidColor", json!({"color": "#ff0000"})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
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
