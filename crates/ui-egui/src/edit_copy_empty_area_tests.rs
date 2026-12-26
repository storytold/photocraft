//! Edit › Copy and Cut with only transparent pixels of the layer selected open an alert that names the command and
//! change nothing (#29664).

use craft::ui::dialog::{HostedAlert, StackDialog};
use photocraft_color::PixelFormat;
use photocraft_engine::Session;
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::control::{ControlRequest, Reply};
use crate::{PhotocraftApp, Services};

/// A `size` document with a new layer that is painted at 0,0 – 8,8. The pixels at 0,16 – 8,24 are transparent but
/// still store a colour, as an eraser leaves them. The painted pixels are on the clipboard.
fn app(size: [u32; 2]) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(Session::new(), Services::default());
    app.run("file.new", json!({"width": size[0], "height": size[1]})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("patch", |doc, active| {
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            surface.write_region(Rect::new(0, 0, 8, 8), &[0.8, 0.2, 0.1, 1.0].repeat(64));
            surface.write_region(Rect::new(0, 16, 8, 24), &[0.8, 0.2, 0.1, 0.0].repeat(64));
            Ok(())
        })
        .unwrap();
    app.run("edit.copy", json!({})).unwrap();
    app
}

/// Picks `id` as the menu does.
fn pick(app: &mut PhotocraftApp, id: &str) -> Result<Value, String> {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, id, json!({}))
}

/// The open alert's message; closes it.
fn take_alert(app: &mut PhotocraftApp) -> Option<String> {
    let alert = app.framework.dialogs.get::<HostedAlert>()?;
    let (id, fields) = (alert.id(), alert.json_fields().unwrap());
    crate::dialogs::testing::confirm(app, id).unwrap();
    fields["message"].as_str().map(str::to_owned)
}

/// The clipboard's pixels, the layer's pixels, the selection and the number of history steps.
fn state(app: &PhotocraftApp) -> (Surface, Surface, Option<Surface>, usize) {
    let st = app.session.active().unwrap();
    let pixels = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().clone();
    (app.session.clipboard.as_ref().unwrap().surface.clone(), pixels, st.doc.selection.clone(), st.history.past_len())
}

#[test]
fn copy_and_cut_of_an_empty_area_alert_with_their_own_name_and_change_nothing() {
    let mut app = app([64, 64]);
    // Never painted, and transparent with a stored colour.
    for y in [40, 16] {
        app.run("select.rect", json!({"x": 0, "y": y, "width": 8, "height": 8})).unwrap();
        let before = state(&app);
        for (id, name) in [("edit.copy", "Copy"), ("edit.cut", "Cut")] {
            let error = pick(&mut app, id).unwrap_err();
            assert!(error.contains(name) && error.contains("empty"), "{id}: {error}");
            assert_eq!(take_alert(&mut app).as_deref(), Some(error.as_str()), "{id} at {y}");
            assert!(state(&app) == before, "{id} at {y} changed something");
        }
    }
    // `engine.execute` gets the error without a dialog.
    let (request, _replies) = ControlRequest::new("engine.execute", json!({"command": "edit.cut"}));
    let ctx = app.ctx().clone();
    let Reply::Done(reply) = crate::control::handle(&mut app, &ctx, &request) else { panic!("an immediate reply") };
    assert!(reply["error"].as_str().is_some_and(|e| e.contains("Cut")), "{reply}");
    assert_eq!(take_alert(&mut app), None);
    // One visible pixel in the selection is enough, however faint the pixel and the selection are.
    app.session
        .edit("faint", |doc, active| {
            let area = Rect::new(0, 40, 8, 48);
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().write_region(area, &[0.8, 0.2, 0.1, 0.004].repeat(64));
            let mut mask = Surface::new(PixelFormat::GRAY8);
            mask.write_region(area, &[0.2; 64]);
            doc.selection = Some(mask);
            Ok(())
        })
        .unwrap();
    pick(&mut app, "edit.copy").unwrap();
    assert_eq!(take_alert(&mut app), None);
}

#[test]
fn a_copy_that_runs_as_a_job_ends_with_the_same_alert() {
    // Past the engine's inline limit (a 4K UHD frame).
    let mut app = app([4000, 3000]);
    app.run("select.rect", json!({"x": 0, "y": 10, "width": 4000, "height": 2990})).unwrap();
    app.background_jobs = true;
    let before = state(&app);
    let started = pick(&mut app, "edit.copy").unwrap();
    assert_eq!(started["pending"], json!(true), "{started}");
    let (ctx, start) = (app.ctx().clone(), std::time::Instant::now());
    while app.session.has_jobs() && start.elapsed() < std::time::Duration::from_secs(10) {
        crate::jobs_ui::tick(&mut app, &ctx);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let alert = take_alert(&mut app).expect("the job's end opens the alert");
    assert!(alert.contains("Copy") && alert.contains("empty"), "{alert}");
    assert!(state(&app) == before);
}
