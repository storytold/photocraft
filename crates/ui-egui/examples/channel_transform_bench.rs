//! Reproducible 24 MP channel-transform measurements; synthetic pixels, no external assets.
//! cargo run --release -p photocraft-ui-egui --example channel_transform_bench
//! Add --set for R+B instead of Red, or --commit-only to omit the interactive preview.
//! Interactive timings include the production app frame; compare only runs with this driver.
use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::{Document, Size};
use photocraft_engine::Session;
use photocraft_geom::Rect;
use photocraft_ui_egui::{PhotocraftApp, Services, transform_tool};
use serde_json::json;
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    let set = args.iter().any(|a| a == "--set");
    let colors = if set { json!({"colors":[0,2]}) } else { json!({"color":0}) };
    let mut doc = Document::with_background("24 MP synthetic channels", Size::new(6000, 4000), ColorMode::Rgb, SampleType::U8, Color::WHITE);
    if let Some(surface) = doc.layers.first_mut().and_then(|l| l.surface_mut()) {
        for y in (0..4000).step_by(128) {
            for x in (0..6000).step_by(128) {
                surface.fill_rect(Rect::new(x, y, (x + 128).min(6000), (y + 128).min(4000)), &[(x % 251) as f32 / 250.0, (y % 241) as f32 / 240.0, 0.6, 0.75]);
            }
        }
    }
    for isolated in [false, true] {
        for rep in 0..3 {
            let mut session = Session::new();
            session.add_document(doc.clone(), None);
            let target = if isolated { colors.clone() } else { json!("pixels") };
            let start = Instant::now();
            session.execute("edit.transform", json!({"target":target,"matrix":[0.9,0,0,0.9,73,41],"interpolation":"bicubic"}))?;
            println!("{}", json!({"case":if isolated { "channel" } else { "composite" },"set":set,"rep":rep,"commit_ms":start.elapsed().as_secs_f64()*1000.0}));
            std::hint::black_box(session.active());
        }
    }
    for rect in [[0.0, 0.0, 6000.0, 4000.0], [1500.0, 1000.0, 4500.0, 3000.0]] {
        let mut session = Session::new();
        session.add_document(doc.clone(), None);
        let warp =
            photocraft_geom::warp::Warp::custom(photocraft_geom::warp::BezierMesh::identity(rect, 1, 1).map_points(|p| [p[0] + 73.0, p[1] + 41.0]), rect);
        let start = Instant::now();
        session.execute("edit.transform.warp", json!({"target":colors,"rect":rect,"warp":warp,"interpolation":"bicubic"}))?;
        println!("{}", json!({"case":"warp","set":set,"rect":rect,"commit_ms":start.elapsed().as_secs_f64()*1000.0}));
        std::hint::black_box(session.active());
    }
    if args.iter().any(|a| a == "--commit-only") {
        return Ok(());
    }
    let mut session = Session::new();
    session.add_document(doc, None);
    session.execute("channel.target", if set { json!({"colors":[0,2]}) } else { json!({"channel":"red"}) })?;
    let mut app = PhotocraftApp::new(session, Services::default());
    app.sync_views();
    let ctx = app.ctx().clone();
    let start = Instant::now();
    transform_tool::begin(&mut app, &ctx)?;
    println!("24MP isolated_begin_ms={:.2}", start.elapsed().as_secs_f64() * 1000.0);
    // The shared canvas takes its app-scope command states from the production frame hooks.
    let mut h = egui_kittest::Harness::builder().with_context(ctx).with_size(egui::vec2(1000.0, 700.0)).with_max_steps(64).build_eframe(move |_| app);
    println!("driver=production_eframe_shared_host");
    let start = Instant::now();
    h.run_steps(2);
    println!("24MP isolated_first_preview_ms={:.2}", start.elapsed().as_secs_f64() * 1000.0);
    if let Some(t) = &mut h.state_mut().ui.transform {
        let before = *t.session.state();
        let mut after = before;
        after.quad = after.quad.map(|p| craft::behavior::kurbo::Point::new(p.x + 20.0, p.y));
        t.session.apply(
            craft::draw::ui::transform::TransformEdit::Box(craft::behavior::EditEvent::set(
                craft::behavior::Mixed::Same(before),
                after,
                "Benchmark drag".into(),
                None,
            )),
            0.0,
        );
    }
    let start = Instant::now();
    h.run_steps(1);
    println!("24MP isolated_geometry_preview_ms={:.2}", start.elapsed().as_secs_f64() * 1000.0);
    h.state_mut().run("channel.setVisible", json!({"channel":"green","visible":true}))?;
    let start = Instant::now();
    h.run_steps(1);
    println!("24MP isolated_eye_preview_ms={:.2}", start.elapsed().as_secs_f64() * 1000.0);
    let start = Instant::now();
    h.run_steps(2);
    println!("24MP isolated_cached_frames_ms={:.2}", start.elapsed().as_secs_f64() * 1000.0);
    let ctx = h.ctx.clone();
    transform_tool::enter_warp(h.state_mut(), &ctx)?;
    let start = Instant::now();
    h.run_steps(1);
    println!("24MP isolated_warp_preview_ms={:.2}", start.elapsed().as_secs_f64() * 1000.0);
    Ok(())
}
