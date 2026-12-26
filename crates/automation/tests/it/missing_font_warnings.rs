//! #3391: `doc.save`, `doc.open`, and type commands emit warnings when text uses a missing font.

use photocraft_automation::Headless;
use serde_json::json;

fn tmp_dir() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "pc-font-warn-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn missing_font_warnings_emitted_in_headless_and_type_commands() {
    let dir = tmp_dir();
    let psd_path = dir.join("card.psd");
    let png_path = dir.join("card.png");

    let mut h = Headless::trusted_local();
    h.handle("doc.new", json!({"width": 600, "height": 300, "background": "white"})).unwrap();

    // 1. type.create with missing font
    let created = h
        .handle("engine.execute", json!({"command": "type.create", "params": {"x": 30, "y": 100, "text": "Headline", "font": "NoSuchFamily123", "size": 40}}))
        .unwrap();
    assert_eq!(created["warnings"], json!(["font 'NoSuchFamily123' is not installed; text may render using a fallback face"]));

    // 2. doc.save card.psd
    let saved_psd = h.handle("doc.save", json!({"path": psd_path.to_str().unwrap()})).unwrap();
    let warnings = saved_psd["warnings"].as_array().expect("warnings array in doc.save");
    assert!(
        warnings.iter().any(|w| w == "font 'NoSuchFamily123' is not installed; text may render using a fallback face"),
        "doc.save PSD warning: {saved_psd}"
    );

    // 3. doc.save card.png
    let saved_png = h.handle("doc.save", json!({"path": png_path.to_str().unwrap()})).unwrap();
    let warnings = saved_png["warnings"].as_array().expect("warnings array in doc.save");
    assert!(
        warnings.iter().any(|w| w == "font 'NoSuchFamily123' is not installed; text may render using a fallback face"),
        "doc.save PNG warning: {saved_png}"
    );

    // 4. doc.close then doc.open
    h.handle("doc.close", json!({})).unwrap();
    let opened = h.handle("doc.open", json!({"path": psd_path.to_str().unwrap()})).unwrap();
    let warnings = opened["warnings"].as_array().expect("warnings array in doc.open");
    assert!(
        warnings.iter().any(|w| w.as_str().unwrap_or("").contains("is not installed; text may render using a fallback face")),
        "doc.open warning: {opened}"
    );

    let _ = std::fs::remove_dir_all(dir);
}

/// A font that arrives while a job holds the document reaches its type layers with the first
/// request after the job ends, as a desktop frame does it.
#[test]
fn type_layers_a_job_held_back_are_redrawn_once_it_ends() {
    use photocraft_doc::{Layer, LayerContent, LayerId};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let mut h = Headless::trusted_local();
    h.handle("doc.new", json!({"width": 200, "height": 100})).unwrap();
    let id = LayerId(h.command_run("type.create", json!({"text": "Hello", "size": 24})).unwrap()["layer"].as_u64().unwrap());
    let mut stale = (*h.session.active().unwrap().doc).clone();
    let Some(Layer { content: LayerContent::Text(t), .. }) = stale.layer_mut(id) else { panic!("not a type layer") };
    t.cache = None;
    h.session.add_document(stale, None);
    let doc = h.session.active().unwrap().doc.id;
    let drawn = |h: &Headless| matches!(&h.session.active().unwrap().doc.layer(id).unwrap().content, LayerContent::Text(t) if t.cache.is_some());

    let gate = Arc::new(AtomicBool::new(false));
    let open = Arc::clone(&gate);
    let work = move |ctx: &photocraft_engine::jobs::JobCtx| {
        while !open.load(Ordering::Relaxed) {
            ctx.check()?;
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        Ok(())
    };
    h.session.start_job("test.gated", json!({}), "Gated Job", true, work, |_, ()| Ok(json!(null))).unwrap();
    h.session.stale_type_layers.push(photocraft_engine::TypeLayerRef { doc, layer: id, first_snapshot: false });
    h.sync_jobs();
    assert!(!drawn(&h), "the document is left alone while the job computes from it");

    gate.store(true, Ordering::Relaxed);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while h.session.job_on(doc).is_some() {
        assert!(std::time::Instant::now() < deadline, "the job never ended");
        std::thread::sleep(std::time::Duration::from_millis(1));
        h.sync_jobs();
    }
    assert!(drawn(&h), "the layer is drawn");
    assert!(h.session.stale_type_layers.is_empty());
}
