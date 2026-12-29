use photocraft_doc::{Affine, Document, Layer, LayerContent, SmartObject, SmartSource};
use photocraft_engine::{Session, prefs::RawDemosaic};
use photocraft_format::SaveOptions;
use photocraft_io::memory::{LOW_MEMORY_RESERVE, MemorySnapshot, with_mock_memory};
use photocraft_raster::{Interrupt, Surface, stored_tiles_bytes};
use photocraft_raw::{DevelopOptions, testgen::DngSpec};
use serde_json::json;
use std::sync::Arc;

#[test]
fn smart_raw_pixels_match_the_explicit_open_recipe() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("pattern.dng");
    let samples = (0..64 * 64).map(|i| (528 + ((i % 64) * 60 + (i / 64) * 7) as u16 % 4000).min(3567)).collect();
    let bytes = DngSpec::cfa(64, 64, samples).build();
    std::fs::write(&path, &bytes).unwrap();

    let mut cached = Vec::new();
    for method in [RawDemosaic::Ahd, RawDemosaic::Bilinear, RawDemosaic::Mhc] {
        let mut app = Session::new();
        app.edit_prefs(|p| p.raw_defaults.demosaic = method);
        app.execute("file.openAsSmartObject", json!({"path": path})).unwrap();
        let doc = &app.active().unwrap().doc;
        let LayerContent::Smart(smart) = &doc.layers[0].content else { panic!("expected the raw smart layer") };

        let opts = DevelopOptions { demosaic: method.method(), ..DevelopOptions::default() };
        let imported = photocraft_io::raw::import_raw_with("pattern.dng", &bytes, &opts).unwrap();
        assert!(!imported.preview_only);
        assert_eq!(imported.document.icc_profile, doc.icc_profile);
        assert_eq!(imported.document.pixel_format(), doc.pixel_format());
        let rebuilt = photocraft_compose::flatten_to_surface(&imported.document, doc.pixel_format(), None);
        assert_eq!(smart.cache.as_ref(), Some(&rebuilt), "raw method {method:?}");
        let mut unloaded = smart.clone();
        unloaded.cache = None;
        let rebuilt_from_recipe = photocraft_io::raw::render_smart_object_recipe(doc, &unloaded, 512 << 20, &photocraft_raster::Interrupt::NONE).unwrap();
        assert_eq!(smart.cache, rebuilt_from_recipe, "native recipe can rebuild the actual saved cache");
        unloaded.transform.m[4] = 1.0;
        assert!(photocraft_io::raw::render_smart_object_recipe(doc, &unloaded, 512 << 20, &photocraft_raster::Interrupt::NONE).unwrap().is_none());
        assert_saved_recipe(doc, method, &bytes);
        assert_compact_cache_policy(doc);
        cached.push(rebuilt);
        assert_engine_save_honors_override(&mut app, &directory.path().join(format!("{}.pcraft", method.method().id())));
    }
    assert_ne!(cached[0], cached[1], "the settings are observable");
    assert_ne!(cached[0], cached[2], "the settings are observable");
}

fn assert_saved_recipe(doc: &photocraft_doc::Document, method: RawDemosaic, source: &[u8]) {
    let saved = photocraft_format::save_to_bytes(doc, &Default::default()).unwrap();
    let archive = photocraft_format::zip::ZipReader::new(&saved).unwrap();
    let manifest = archive.read(archive.find("manifest.json").unwrap(), 64 * 1024).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&manifest).unwrap();
    let layer = &json["document"]["layers"][0]["content"];
    assert!(layer["cache"].is_object(), "regular saves still carry the rendered cache");
    assert_eq!(layer["raw_render_recipe"]["demosaic"], json!(method.method().id()));
    assert_eq!(layer["raw_render_recipe"]["version"], json!(1));
    assert_eq!(layer["raw_render_recipe"]["source_hash"], json!(blake3::hash(source).as_bytes()));
}

fn assert_compact_cache_policy(doc: &photocraft_doc::Document) {
    let keep = photocraft_io::ExportOptions { pcraft_full_composite: true, ..Default::default() };
    let compact = photocraft_io::ExportOptions { pcraft_render_caches: false, ..keep.clone() };
    let regular = photocraft_io::export(doc, "ordinary.pcraft", &keep).unwrap();
    let smaller = photocraft_io::export(doc, "ordinary.pcraft", &compact).unwrap();
    let regular_doc = photocraft_format::load_from_bytes(&regular.bytes).unwrap();
    let smaller_doc = photocraft_format::load_from_bytes(&smaller.bytes).unwrap();
    let LayerContent::Smart(regular_smart) = &regular_doc.layers[0].content else { panic!("expected smart object") };
    let LayerContent::Smart(compact_smart) = &smaller_doc.layers[0].content else { panic!("expected smart object") };
    assert!(regular_smart.cache.is_some());
    assert!(compact_smart.cache.is_none());
    assert_eq!(compact_smart.source, regular_smart.source);
    assert_eq!(compact_smart.raw_render_recipe, regular_smart.raw_render_recipe);
    assert!(smaller.bytes.len() < regular.bytes.len());
    assert_eq!(photocraft_format::read_full_composite(&smaller.bytes).unwrap(), photocraft_format::read_full_composite(&regular.bytes).unwrap());
    assert_native_reopens(&smaller.bytes, regular_smart.cache.as_ref().unwrap());
    assert_unusable_recipe_warns(smaller_doc);

    let mut changed = doc.clone();
    let LayerContent::Smart(smart) = &mut changed.layers[0].content else { panic!("expected smart object") };
    smart.cache.as_mut().unwrap().write_region(photocraft_geom::Rect::new(0, 0, 1, 1), &[0.0, 1.0, 0.0, 1.0]);
    let changed_cache = smart.cache.clone();
    let rebuilt = photocraft_io::export(&changed, "changed.pcraft", &compact).unwrap();
    let changed_back = photocraft_format::load_from_bytes(&rebuilt.bytes).unwrap();
    let LayerContent::Smart(saved) = &changed_back.layers[0].content else { panic!("expected smart object") };
    assert_eq!(saved.cache, changed_cache, "a cache with different rendered pixels cannot be discarded");
}

fn assert_native_reopens(bundle: &[u8], expected: &photocraft_raster::Surface) {
    let mut reopened = Session::new();
    reopened.edit_prefs(|prefs| prefs.raw_defaults.demosaic = RawDemosaic::Bilinear);
    let result = photocraft_engine::file_cmds::open_bytes_as(&mut reopened, "ordinary.pcraft", bundle, None, None).unwrap();
    let doc = &reopened.active().unwrap().doc;
    let LayerContent::Smart(smart) = &doc.layers[0].content else { panic!("expected smart object") };
    assert_eq!(smart.cache.as_ref(), Some(expected), "native open reconstructs the exact recorded pixels using the saved demosaic");
    assert_eq!(result["warnings"], json!([]));
}

fn assert_unusable_recipe_warns(mut doc: photocraft_doc::Document) {
    let LayerContent::Smart(smart) = &doc.layers[0].content else { panic!("expected smart object") };
    let mut stale = smart.raw_render_recipe.clone().unwrap();
    stale.source_hash[0] ^= 1;
    for recipe in [None, Some(stale)] {
        let LayerContent::Smart(smart) = &mut doc.layers[0].content else { panic!("expected smart object") };
        smart.raw_render_recipe = recipe;
        let bundle = photocraft_format::save_to_bytes(&doc, &Default::default()).unwrap();
        let mut reopened = Session::new();
        let result = photocraft_engine::file_cmds::open_bytes_as(&mut reopened, "legacy.pcraft", &bundle, None, None).unwrap();
        assert_eq!(result["warnings"].as_array().unwrap().len(), 1);
        assert!(result["warnings"][0].as_str().unwrap().contains("pattern"));
    }
}

fn assert_engine_save_honors_override(session: &mut Session, path: &std::path::Path) {
    session.execute("file.saveACopy", json!({"path": path, "pcraftRenderCaches": false})).unwrap();
    let written = photocraft_format::load_path(path).unwrap();
    let LayerContent::Smart(smart) = &written.layers[0].content else { panic!("expected smart object") };
    assert!(smart.cache.is_none(), "Save a Copy must pass the explicit omission option to the encoder");
}

fn doc_with_pcraft_raw_cache() -> Document {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("recovery-budget.dng");
    let samples = (0..64 * 64).map(|i| 4096 + ((i * 113) % 4000) as u16).collect();
    std::fs::write(&path, DngSpec::cfa(64, 64, samples).build()).unwrap();
    let mut session = Session::new();
    session.execute("file.openAsSmartObject", json!({ "path": path })).unwrap();
    session.active().unwrap().doc.as_ref().clone()
}

/// What Place gives for the bundle of `doc` with all its caches: the pixels in the profile of the new document they go to.
fn placed_with_caches(doc: &Document) -> Surface {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("with-caches.pcraft");
    std::fs::write(&path, photocraft_format::save_to_bytes(doc, &Default::default()).unwrap()).unwrap();
    let mut host = Session::new();
    host.execute("file.new", json!({ "width": doc.size.width, "height": doc.size.height, "depth": doc.depth.bits() })).unwrap();
    host.execute("file.placeEmbedded", json!({ "path": path, "scale": 100 })).unwrap();
    raw_cache(host.active().unwrap().doc.layers.last().unwrap()).unwrap().clone()
}

fn raw_cache(layer: &Layer) -> Option<&Surface> {
    let LayerContent::Smart(smart) = &layer.content else { panic!("expected a Smart Object") };
    smart.cache.as_ref()
}

#[test]
fn cooperative_place_yields_between_raw_cache_recoveries() {
    use photocraft_engine::jobs::{JobOutcome, Started};
    use photocraft_io::raw::decodes_on_this_thread;

    let mut doc = doc_with_pcraft_raw_cache();
    for name in ["Second", "Third"] {
        doc.layers.push(Layer::new(name, doc.layers[0].content.clone()));
    }
    let expected = placed_with_caches(&doc);
    for layer in &mut doc.layers {
        let LayerContent::Smart(smart) = &mut layer.content else { panic!("expected a RAW Smart Object") };
        smart.cache = None;
    }
    let compact = photocraft_format::save_to_bytes(&doc, &Default::default()).unwrap();
    for cancel in [false, true] {
        let mut host = Session::new();
        host.execute("file.new", json!({ "width": doc.size.width, "height": doc.size.height, "depth": doc.depth.bits() })).unwrap();
        host.set_cooperative_jobs(true);
        host.set_job_step_budget(std::time::Duration::ZERO);
        let original = Arc::clone(&host.active().unwrap().doc);
        let Started::Job(id) = host.start_place_bytes("compact.pcraft", compact.clone(), None, json!({ "scale": 100 })).unwrap() else {
            panic!("cooperative Place should start a job")
        };
        let start = decodes_on_this_thread();
        let outcome = (0..100)
            .find_map(|_| {
                let before = decodes_on_this_thread();
                let events = host.poll_jobs();
                let after = decodes_on_this_thread();
                assert!(after - before <= 1, "one poll decoded {} RAW layers", after - before);
                if cancel && before == start && after > before {
                    assert!(host.cancel_job(id));
                }
                events.into_iter().find(|event| event.id == id).map(|event| event.outcome)
            })
            .expect("the small Place job should finish");
        if cancel {
            assert_eq!(outcome, JobOutcome::Cancelled);
            assert_eq!(decodes_on_this_thread() - start, 1);
            assert!(Arc::ptr_eq(&original, &host.active().unwrap().doc));
        } else {
            assert!(matches!(outcome, JobOutcome::Done(_)), "{outcome:?}");
            assert_eq!(decodes_on_this_thread() - start, doc.layers.len());
            let placed = raw_cache(host.active().unwrap().doc.layers.last().unwrap()).unwrap();
            let bounds = expected.content_bounds();
            assert!(!bounds.is_empty());
            assert_eq!(placed.read_region(bounds), expected.read_region(bounds));
        }
    }
}

#[test]
fn refreshing_a_compact_native_smart_object_keeps_its_recovered_raw_pixels() {
    let inner = doc_with_pcraft_raw_cache();
    let expected_cache = raw_cache(&inner.layers[0]).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nested-raw.pcraft");
    let options = photocraft_io::ExportOptions { pcraft_render_caches: false, ..Default::default() };
    let compact = photocraft_io::export(&inner, "nested-raw.pcraft", &options).unwrap();
    let mut omitted = photocraft_format::load_from_bytes(&compact.bytes).unwrap();
    assert!(raw_cache(&omitted.layers[0]).is_none());
    std::fs::write(&path, &compact.bytes).unwrap();

    let mut session = Session::new();
    session.execute("edit.colorSettings", json!({ "askOnMismatch": false })).unwrap();
    let opened = session.execute("file.openAsSmartObject", json!({ "path": path })).unwrap();
    assert_eq!(opened["warnings"], json!([]));
    let outer = &session.active().unwrap().doc;
    let initial = raw_cache(&outer.layers[0]).unwrap();
    let bounds = expected_cache.content_bounds();
    assert!(!bounds.is_empty());
    assert_eq!(initial.read_region(bounds), expected_cache.read_region(bounds));
    let mut placed = Session::new();
    placed.execute("file.new", json!({ "width": inner.size.width, "height": inner.size.height, "depth": inner.depth.bits() })).unwrap();
    placed.execute("file.placeEmbedded", json!({ "path": path, "scale": 100 })).unwrap();
    let placed_layer = placed.active().unwrap().doc.layers.last().unwrap();
    assert_eq!(raw_cache(placed_layer).unwrap().read_region(bounds), placed_with_caches(&inner).read_region(bounds));
    let mut refreshed = outer.layers[0].clone();
    assert!(photocraft_engine::smart_cmds::refresh_layer(outer, &mut refreshed).unwrap());
    assert_eq!(raw_cache(&refreshed).unwrap().read_region(bounds), initial.read_region(bounds));

    let LayerContent::Smart(missing) = &mut omitted.layers[0].content else { panic!("expected a RAW Smart Object") };
    missing.raw_render_recipe.as_mut().unwrap().source_hash[0] ^= 1;
    let unreadable = photocraft_format::save_to_bytes(&omitted, &Default::default()).unwrap();
    let LayerContent::Smart(smart) = &mut refreshed.content else { panic!("expected a Smart Object") };
    smart.source = SmartSource::Embedded { file_name: "stale-raw.pcraft".into(), bytes: Arc::new(unreadable) };
    let error = photocraft_engine::smart_cmds::refresh_layer(outer, &mut refreshed).unwrap_err();
    assert!(error.to_string().contains("recovery-budget"));
    assert_eq!(raw_cache(&refreshed).unwrap().read_region(bounds), initial.read_region(bounds), "an incomplete refresh retains the previous image");
}

#[test]
fn pcraft_save_budget_accounts_for_each_omitted_layer_in_native_open_order() {
    let mut doc = doc_with_pcraft_raw_cache();
    let cache = raw_cache(&doc.layers[0]).unwrap().clone();
    let content = doc.layers[0].content.clone();
    doc.layers.push(Layer::new("Second RAW", content));
    let retained_bytes = stored_tiles_bytes(cache.tile_count() as u64, &cache.format());
    let raw_peak = 3 * (64 * 64 * 16 + retained_bytes + (16 << 20));
    let memory = MemorySnapshot { available_ram: Some(LOW_MEMORY_RESERVE + raw_peak + retained_bytes / 2), ..Default::default() };
    let selection = with_mock_memory(memory, || photocraft_io::raw::smart_object_cache_omissions(&doc, &Interrupt::NONE)).unwrap();
    assert_eq!(selection, [doc.layers[0].id].into_iter().collect(), "reopening must leave room for the first layer's rebuilt tiles");

    let options = SaveOptions { omit_smart_object_caches: selection, ..Default::default() };
    let bundle = photocraft_format::save_to_bytes(&doc, &options).unwrap();
    let mut loaded = photocraft_format::load_from_bytes(&bundle).unwrap();
    assert!(raw_cache(&loaded.layers[0]).is_none());
    assert_eq!(raw_cache(&loaded.layers[1]), Some(&cache));
    let ctx = photocraft_engine::jobs::JobCtx::new();
    assert!(with_mock_memory(memory, || photocraft_engine::file_cmds::recover_native_embedded_caches(&mut loaded, &ctx)).unwrap());
    assert_eq!(raw_cache(&loaded.layers[0]), Some(&cache));
    assert_eq!(raw_cache(&loaded.layers[1]), Some(&cache));
    assert!(photocraft_io::open_warnings(&loaded).is_empty());
}

#[test]
fn pcraft_save_keeps_raw_pixels_when_the_file_already_needs_recovery() {
    use photocraft_codecs::{ChannelLayout, Format, Image};

    let mut doc = doc_with_pcraft_raw_cache();
    let image = Image::from_u8(2, 2, ChannelLayout::Rgba, [20, 30, 40, 255].repeat(4)).unwrap();
    let bytes = photocraft_codecs::encode(&image, Format::Png, &Default::default()).unwrap();
    let source = SmartSource::Embedded { file_name: "existing.png".into(), bytes: Arc::new(bytes) };
    let art = LayerContent::Smart(SmartObject::new(source, Affine::IDENTITY, None));
    doc.layers.insert(0, Layer::new("Existing missing PNG", art));
    let selection = photocraft_io::raw::smart_object_cache_omissions(&doc, &Interrupt::NONE).unwrap();
    assert!(selection.is_empty(), "an already missing embedded PNG may need the recovery room");

    doc.layers.remove(0);
    let raw = doc.layers[0].content.clone();
    doc.layers.push(Layer::new("Existing missing RAW", raw));
    let LayerContent::Smart(missing) = &mut doc.layers[1].content else { panic!("expected a Smart Object") };
    missing.cache = None;
    let selection = photocraft_io::raw::smart_object_cache_omissions(&doc, &Interrupt::NONE).unwrap();
    assert!(selection.is_empty(), "the same policy applies to a previously missing RAW cache");

    let LayerContent::Smart(missing) = &mut doc.layers[1].content else { panic!("expected a Smart Object") };
    missing.raw_render_recipe = None;
    assert!(photocraft_io::raw::smart_object_cache_omissions(&doc, &Interrupt::NONE).unwrap().is_empty());
}
