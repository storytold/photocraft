//! Neon Glow's colour default: until a colour is picked, the glow is pure blue (0, 0, 255), and the
//! Glow Color swatch starts with that same blue.

use super::*;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.session.execute("file.new", json!({"width": 90, "height": 60, "depth": 16})).unwrap();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("paint", |doc, active| {
            let s = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            for y in 0..60 {
                for x in 0..90 {
                    let v = ((x / 6 + y / 6) % 2) as f32;
                    s.write_pixel(x, y, &[v, 0.4, 1.0 - v, 1.0]);
                }
            }
            Ok(())
        })
        .unwrap();
    app.sync_views();
    app
}

#[test]
fn neon_glow_default_colour_is_pure_blue() {
    // The engine's default effect colour, used when no colour is recorded.
    assert_eq!(photocraft_algo::GalleryEffect::new(GalleryFilter::NeonGlow).color, [0.0, 0.0, 1.0, 1.0]);

    // The gallery's Glow Color row starts at that blue, so the swatch and the render agree.
    let mut app = app();
    open(&mut app).unwrap();
    let ctx = app.ctx().clone();
    crate::control::dialogs::workspace_ui(&mut app, &ctx, KEY, &json!({"filter": "neonGlow"})).unwrap();
    let glow: Vec<f64> = describe(&app).unwrap()["effects"][0]["params"]["glowColor"]
        .as_array()
        .expect("a Glow Color value")
        .iter()
        .filter_map(Value::as_f64)
        .collect();
    assert_eq!(glow.len(), 3, "{glow:?}");
    assert!(glow.iter().zip([0.0, 0.0, 1.0]).all(|(a, b)| (a - b).abs() < 1e-6), "{glow:?}");
}
