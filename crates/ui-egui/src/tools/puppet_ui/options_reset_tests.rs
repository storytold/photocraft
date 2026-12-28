use super::*;

fn paint_app(width: u32, height: u32, fill: Rect) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.session.execute("file.new", json!({"width": width, "height": height, "depth": 8})).unwrap();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(fill, &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    app.sync_views();
    app
}

fn open(app: &mut PhotocraftApp) -> Value {
    let ctx = app.ctx().clone();
    begin(app, &ctx, "edit.puppetWarp").unwrap();
    app.distort.puppet.as_ref().unwrap().describe()
}

fn check_defaults(v: &Value, when: &str) {
    assert_eq!(v["mode"].as_str(), Some("normal"), "{when}");
    assert_eq!(v["density"].as_str(), Some("normal"), "{when}");
    assert_eq!(v["expansion"].as_f64(), Some(2.0), "{when}");
}

#[test]
fn a_new_session_starts_at_the_defaults_after_cancel_and_commit() {
    let mut app = paint_app(100, 80, Rect::new(20, 30, 80, 50));
    open(&mut app);
    control(&mut app, &json!({"mode": "rigid", "density": "more", "expansion": 20})).unwrap();
    control(&mut app, &json!({"cancel": true})).unwrap();
    check_defaults(&open(&mut app), "after cancel");
    control(&mut app, &json!({"mode": "distort", "density": "fewer", "expansion": 8})).unwrap();
    control(&mut app, &json!({"commit": true})).unwrap();
    check_defaults(&open(&mut app), "after commit");
}

#[test]
fn show_mesh_still_carries_over() {
    let mut app = paint_app(100, 80, Rect::new(20, 30, 80, 50));
    open(&mut app);
    control(&mut app, &json!({"showMesh": false})).unwrap();
    control(&mut app, &json!({"cancel": true})).unwrap();
    open(&mut app);
    assert!(!app.distort.puppet.as_ref().unwrap().warp.show_mesh());
    assert!(!app.ui.view.show.mesh);
}
