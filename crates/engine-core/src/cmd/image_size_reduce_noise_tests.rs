//! #14792: `image.imageSize` with `noise`. The dialog row is tested in `photocraft-ui-egui`.

use super::*;

fn session(mode: &str, depth: u8) -> Session {
    let mut session = crate::session();
    session.execute("file.new", json!({"width": 8, "height": 8, "mode": mode, "depth": depth, "background": "transparent"})).unwrap();
    session
        .edit("synthetic noise", |doc, active| {
            let format = doc.pixel_format();
            let mut samples = Vec::new();
            for y in 0..8 {
                for x in 0..8 {
                    for channel in 0..format.mode.color_channels() {
                        samples.push(if (x + y + channel) % 2 == 0 { 0.25 } else { 0.75 });
                    }
                    if format.alpha {
                        samples.push(1.0);
                    }
                }
            }
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().try_write_region(Rect::new(0, 0, 8, 8), &samples).unwrap();
            Ok(())
        })
        .unwrap();
    session
}

fn surface(session: &Session) -> &Surface {
    let state = session.active().unwrap();
    state.doc.layer(state.active_layer.unwrap()).unwrap().surface().unwrap()
}

fn pixels(session: &Session) -> Vec<u32> {
    surface(session).try_read_region(session.active().unwrap().doc.bounds()).unwrap().into_iter().map(f32::to_bits).collect()
}

fn resize(session: &mut Session, method: &str, side: u32, noise: Option<Value>) {
    let mut params = json!({"width": side, "height": side, "resample": method});
    if let Some(noise) = noise {
        params["noise"] = noise;
    }
    session.execute("image.imageSize", params).unwrap();
}

#[test]
fn zero_noise_matches_omission_for_existing_preserve_details_models_and_depths() {
    for mode in ["rgb", "grayscale", "cmyk"] {
        for depth in [8, 16, 32] {
            let mut old = session(mode, depth);
            let mut zero = session(mode, depth);
            resize(&mut old, "preserveDetails", 16, None);
            resize(&mut zero, "preserveDetails", 16, Some(json!(0)));
            assert_eq!(pixels(&zero), pixels(&old), "{mode}/{depth}");
            assert_eq!(surface(&zero).format(), surface(&old).format());
        }
    }
}

#[test]
fn authored_noise_is_strict_and_atomic_even_for_an_inactive_method() {
    for value in [Value::Null, json!(true), json!("50"), json!(-1), json!(101), json!(1.5), json!(50.0), json!({})] {
        let mut session = session("rgb", 8);
        let before = session.active().unwrap().doc.clone();
        let revision = session.active().unwrap().revision;
        let history = session.active().unwrap().history.past_len();
        let error = session.execute("image.imageSize", json!({"width": 16, "resample": "none", "noise": value})).unwrap_err();
        assert!(matches!(error, EngineError::BadParams { .. }), "{value}: {error}");
        let state = session.active().unwrap();
        assert!(std::sync::Arc::ptr_eq(&before, &state.doc));
        assert_eq!(state.revision, revision);
        assert_eq!(state.history.past_len(), history);
    }
}

#[test]
fn other_methods_shrink_and_same_size_keep_their_existing_pixels() {
    for (method, side) in [("nearest", 16), ("bicubic", 16), ("automatic", 16), ("none", 16), ("preserveDetails", 4), ("preserveDetails", 8)] {
        let mut old = session("rgb", 8);
        let mut noise = session("rgb", 8);
        resize(&mut old, method, side, None);
        resize(&mut noise, method, side, Some(json!(100)));
        assert_eq!(noise.active().unwrap().doc.size, old.active().unwrap().doc.size);
        assert_eq!(pixels(&noise), pixels(&old), "{method}/{side}");
    }
}

#[test]
fn positive_noise_dispatches_the_original_worker_after_actual_preserve_details() {
    for depth in [8, 16] {
        let mut old = session("rgb", depth);
        let mut noisy = session("rgb", depth);
        resize(&mut old, "preserveDetails", 16, Some(json!(0)));
        let expected =
            photocraft_algo::resize_noise::reduce_noise(surface(&old).clone(), Rect::new(0, 0, 16, 16), 100, 64 << 20, &photocraft_raster::Interrupt::NONE)
                .unwrap();
        resize(&mut noisy, "preserveDetails", 16, Some(json!(100)));
        assert_eq!(pixels(&noisy), expected.try_read_region(Rect::new(0, 0, 16, 16)).unwrap().into_iter().map(f32::to_bits).collect::<Vec<_>>());
        assert_ne!(pixels(&noisy), pixels(&old));
    }
}

#[test]
fn noise_resample_is_one_history_step_and_undo_redo_preserves_exact_pixels() {
    let mut session = session("rgb", 8);
    let before = pixels(&session);
    let steps = session.active().unwrap().history.past_len();
    resize(&mut session, "preserveDetails", 16, Some(json!(50)));
    let after = pixels(&session);
    assert_eq!(session.active().unwrap().history.past_len(), steps + 1);
    session.execute("edit.undo", json!({})).unwrap();
    assert_eq!(session.active().unwrap().doc.size, Size::new(8, 8));
    assert_eq!(pixels(&session), before);
    session.execute("edit.redo", json!({})).unwrap();
    assert_eq!(session.active().unwrap().doc.size, Size::new(16, 16));
    assert_eq!(pixels(&session), after);
}

#[test]
fn worker_failure_in_the_actual_edit_route_publishes_no_partial_document_or_history() {
    let mut session = session("rgb", 8);
    let before = session.active().unwrap().doc.clone();
    let revision = session.active().unwrap().revision;
    let history = session.active().unwrap().history.past_len();
    let error = session
        .edit("Image Size", |doc, _| resample_doc_with_noise(doc, "image.imageSize", 16, 16, Resample::PreserveDetails, true, Some((50, 0))))
        .unwrap_err();
    assert!(error.to_string().contains("limit is 0"), "{error}");
    let state = session.active().unwrap();
    assert!(std::sync::Arc::ptr_eq(&before, &state.doc));
    assert_eq!(state.revision, revision);
    assert_eq!(state.history.past_len(), history);
}

#[test]
fn noise_admission_charges_the_sequential_high_water_instead_of_a_sum_per_layer() {
    let mut session = session("rgb", 8);
    let initial = image_size_noise_peak(&session.active().unwrap().doc, 16, 16).unwrap().worker_bytes;
    assert!(initial > 0);
    let old_need = crate::memory_gate::image_size_need(&session.active().unwrap().doc, 16, 16);
    session
        .edit("second layer", |doc, _| {
            doc.layers.push(doc.layers.first().unwrap().duplicate());
            Ok(())
        })
        .unwrap();
    assert_eq!(image_size_noise_peak(&session.active().unwrap().doc, 16, 16).unwrap().worker_bytes, initial);
    assert!(crate::memory_gate::image_size_need(&session.active().unwrap().doc, 16, 16) > old_need);
}

#[test]
fn twenty_four_megapixel_domain_admission_does_not_multiply_output_storage_by_nine() {
    for depth in [8, 16, 32] {
        let mut session = session("rgb", depth);
        session
            .edit("synthetic canvas and actual resampler support", |doc, active| {
                doc.size = Size::new(3000, 2000);
                // The worker now budgets actual resampler support, not canvas space.
                // Two stored corners give this estimator fixture a real full-span output.
                doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().write_pixel(2999, 1999, &[0.75, 0.75, 0.75, 1.0]);
                Ok(())
            })
            .unwrap();
        let doc = &session.active().unwrap().doc;
        let peak = image_size_noise_peak(doc, 6000, 4000).unwrap().worker_bytes;
        let tile_storage = 384 * 256 * 256 * doc.pixel_format().bytes_per_pixel();
        assert!(peak >= tile_storage);
        assert!(peak < tile_storage + (2 << 20), "depth{depth}: {peak}");
    }
}

#[test]
fn excessive_noise_workspace_refuses_before_document_or_history_changes() {
    let mut session = session("rgb", 8);
    session
        .edit("distant synthetic content", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().write_pixel(150_000, 150_000, &[1.0, 1.0, 1.0, 1.0]);
            Ok(())
        })
        .unwrap();
    let before = session.active().unwrap().doc.clone();
    let history = session.active().unwrap().history.past_len();
    let error = session.execute("image.imageSize", json!({"width": 16, "height": 16, "resample": "preserveDetails", "noise": 50})).unwrap_err();
    assert!(error.to_string().contains("noise workspace"), "{error}");
    assert!(std::sync::Arc::ptr_eq(&before, &session.active().unwrap().doc));
    assert_eq!(session.active().unwrap().history.past_len(), history);
}

#[test]
fn masks_and_alpha_channels_keep_bilinear_while_colour_noise_changes() {
    fn masked() -> Session {
        let mut session = session("rgb", 8);
        session
            .edit("mask and channel", |doc, active| {
                let mut mask = photocraft_doc::LayerMask::hide_all();
                mask.surface.fill_rect(Rect::new(1, 1, 5, 5), &[1.0]);
                doc.channels.push(photocraft_doc::AlphaChannel::new("Synthetic alpha", mask.surface.clone()));
                doc.layer_mut(active.unwrap()).unwrap().mask = Some(mask);
                Ok(())
            })
            .unwrap();
        session
    }
    let mut old = masked();
    let mut noise = masked();
    resize(&mut old, "preserveDetails", 16, None);
    resize(&mut noise, "preserveDetails", 16, Some(json!(100)));
    let a = &old.active().unwrap().doc;
    let b = &noise.active().unwrap().doc;
    assert_eq!(
        a.layers[0].mask.as_ref().unwrap().surface.try_read_region(a.bounds()).unwrap(),
        b.layers[0].mask.as_ref().unwrap().surface.try_read_region(b.bounds()).unwrap()
    );
    assert_eq!(a.channels[0].surface.try_read_region(a.bounds()).unwrap(), b.channels[0].surface.try_read_region(b.bounds()).unwrap());
    assert_ne!(pixels(&old), pixels(&noise));
}

#[test]
#[cfg(all(not(target_arch = "wasm32"), target_pointer_width = "64"))]
fn smart_cache_fallback_smoothing_failure_rolls_back_the_real_edit_and_then_can_commit() {
    let mut session = session("rgb", 8);
    session
        .edit("unrenderable embedded source with retained pixels", |doc, active| {
            let layer = doc.layer_mut(active.unwrap()).unwrap();
            let cache = layer.surface().unwrap().clone();
            layer.content = LayerContent::Smart(photocraft_doc::SmartObject::new(
                photocraft_doc::SmartSource::Embedded { file_name: "synthetic-invalid.psd".into(), bytes: std::sync::Arc::new(b"8BPS".to_vec()) },
                photocraft_geom::Affine::IDENTITY,
                Some(cache),
            ));
            Ok(())
        })
        .unwrap();
    let before = session.active().unwrap().doc.clone();
    let history = session.active().unwrap().history.past_len();
    let revision = session.active().unwrap().revision;
    // Prove the real fallback prerequisites, rather than relying on a filename or a mock.
    let mut probe = (*before).clone();
    assert_eq!(probe.layers.len(), 1);
    assert!(probe.layers[0].fill_cache.is_none());
    let taken = crate::smart_cmds::take_caches(&mut probe.layers);
    assert_eq!(taken.len(), 1);
    crate::canvas_geom::refresh(&mut probe, crate::canvas_geom::Refresh::All);
    assert!(probe.layers[0].surface().is_none(), "invalid embedded bytes cannot rebuild the smart cache");
    let error = session
        .edit("Image Size", |doc, _| resample_doc_with_noise(doc, "image.imageSize", 16, 16, Resample::PreserveDetails, true, Some((50, 0))))
        .unwrap_err();
    assert!(error.to_string().contains("limit is 0"), "failure must come from smoothing: {error}");
    let state = session.active().unwrap();
    assert!(std::sync::Arc::ptr_eq(&before, &state.doc));
    assert_eq!(state.history.past_len(), history);
    assert_eq!(state.revision, revision);
    assert_eq!(crate::memory_gate::image_size_need(&before, 16, 16), u64::MAX, "the existing unknown-source admission sentinel");
    let base = resize_surface_in_canvas(surface(&session), 2.0, 2.0, Resample::PreserveDetails, Rect::new(0, 0, 8, 8));
    let expected = photocraft_algo::resize_noise::reduce_noise(base, Rect::new(0, 0, 16, 16), 50, 64 << 20, &photocraft_raster::Interrupt::NONE).unwrap();
    // On native the existing sentinel admits cached fallback; the worker's own checked
    // budget still applies. The normal command must preserve that policy.
    session.execute("image.imageSize", json!({"width": 16, "height": 16, "resample": "preserveDetails", "noise": 50})).unwrap();
    assert_eq!(pixels(&session), expected.try_read_region(Rect::new(0, 0, 16, 16)).unwrap().into_iter().map(f32::to_bits).collect::<Vec<_>>());
    assert_eq!(session.active().unwrap().history.past_len(), history + 1);
    session.execute("edit.undo", json!({})).unwrap();
    assert_eq!(*session.active().unwrap().doc, *before);
}

#[test]
fn one_distant_pixel_does_not_charge_the_empty_span_back_to_the_canvas() {
    let mut session = session("rgb", 8);
    session
        .edit("one off-canvas pixel", |doc, active| {
            let mut far = Surface::new(doc.pixel_format());
            far.write_pixel(150_000, 150_000, &[0.75, 0.25, 0.5, 1.0]);
            *doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap() = far;
            Ok(())
        })
        .unwrap();
    let peak = image_size_noise_peak(&session.active().unwrap().doc, 16, 16).unwrap().worker_bytes;
    assert!(peak > 0 && peak < 8 << 20, "only actual output and halo tiles: {peak}");
    let before = surface(&session).clone();
    let resized = resize_surface_in_canvas(&before, 2.0, 2.0, Resample::PreserveDetails, Rect::new(0, 0, 8, 8));
    let domain = scaled_rect(before.content_bounds().union(&Rect::new(0, 0, 8, 8)), 2.0, 2.0);
    let expected = photocraft_algo::resize_noise::reduce_noise(resized, domain, 50, peak, &photocraft_raster::Interrupt::NONE).unwrap();
    resize(&mut session, "preserveDetails", 16, Some(json!(50)));
    assert_eq!(*surface(&session), expected);
    assert!(surface(&session).tile(photocraft_geom::TileCoord::new(0, 0)).is_none());
}

#[test]
fn generated_shape_and_text_caches_require_no_noise_workspace_before_refresh() {
    for shape in [true, false] {
        let mut session = session("rgb", 8);
        session
            .edit("cached generated content", |doc, active| {
                let layer = doc.layer_mut(active.unwrap()).unwrap();
                let cache = layer.surface().unwrap().clone();
                layer.content = if shape {
                    LayerContent::Shape(photocraft_doc::ShapeLayer {
                        path: photocraft_vector::shapes::rect(1.0, 1.0, 4.0, 4.0),
                        fill: Some(photocraft_doc::Fill::Solid(photocraft_color::Color::BLACK)),
                        cache: Some(cache),
                        ..Default::default()
                    })
                } else {
                    let text = photocraft_doc::TextLayer {
                        text: "Hi".into(),
                        font_family: "".into(),
                        cache: Some(cache),
                        cache_from_file: Some(true),
                        ..Default::default()
                    };
                    assert!(!crate::canvas_geom::keeps_own_pixels(&text), "the default face is regenerated");
                    LayerContent::Text(text)
                };
                Ok(())
            })
            .unwrap();
        assert_eq!(image_size_noise_peak(&session.active().unwrap().doc, 16, 16).unwrap().worker_bytes, 0);
        let mut legacy = (*session.active().unwrap().doc).clone();
        resample_doc_with_noise(&mut legacy, "image.imageSize", 16, 16, Resample::PreserveDetails, true, None).unwrap();
        // A worker budget of zero proves neither discarded content cache is smoothed.
        session.edit("Image Size", |doc, _| resample_doc_with_noise(doc, "image.imageSize", 16, 16, Resample::PreserveDetails, true, Some((100, 0)))).unwrap();
        assert_eq!(*session.active().unwrap().doc, legacy, "shape={shape}");
    }
}

#[test]
fn imported_own_pixel_text_keeps_smoothing_and_its_transactional_budget() {
    let mut session = session("rgb", 8);
    session
        .edit("imported unavailable face", |doc, active| {
            let layer = doc.layer_mut(active.unwrap()).unwrap();
            let text = photocraft_doc::TextLayer {
                text: "Hi".into(),
                font_family: "No Such Font Reduce Noise 14792".into(),
                cache: Some(layer.surface().unwrap().clone()),
                cache_from_file: Some(true),
                ..Default::default()
            };
            assert!(crate::canvas_geom::keeps_own_pixels(&text));
            layer.content = LayerContent::Text(text);
            Ok(())
        })
        .unwrap();
    let before = session.active().unwrap().doc.clone();
    let history = session.active().unwrap().history.past_len();
    let error = session
        .edit("Image Size", |doc, _| resample_doc_with_noise(doc, "image.imageSize", 16, 16, Resample::PreserveDetails, true, Some((100, 0))))
        .unwrap_err();
    assert!(error.to_string().contains("limit is 0"));
    assert!(std::sync::Arc::ptr_eq(&before, &session.active().unwrap().doc));
    assert_eq!(session.active().unwrap().history.past_len(), history);
    let peak = image_size_noise_peak(&before, 16, 16).unwrap().worker_bytes;
    assert!(peak > 0);
    let base = resize_surface_in_canvas(surface(&session), 2.0, 2.0, Resample::PreserveDetails, before.bounds());
    let expected = photocraft_algo::resize_noise::reduce_noise(base, Rect::new(0, 0, 16, 16), 100, peak, &photocraft_raster::Interrupt::NONE).unwrap();
    resize(&mut session, "preserveDetails", 16, Some(json!(100)));
    assert_eq!(*surface(&session), expected);
}

#[test]
fn output_support_and_tile_halo_cover_actual_resamples_across_rounding_and_edges() {
    use photocraft_geom::TileCoord;
    let cases = [
        (Rect::new(-3, -5, 4, 3), 1.3, 0.7, Resample::PreserveDetails),
        (Rect::new(253, 255, 260, 263), 0.7, 1.3, Resample::PreserveDetails),
        (Rect::new(-259, -257, -252, -249), 2.0, 2.0, Resample::PreserveDetails),
        (Rect::new(-3, 253, 4, 261), 1.3, 0.7, Resample::Bicubic),
        (Rect::new(253, -5, 260, 3), 0.7, 1.3, Resample::BicubicAutomatic),
        (Rect::new(i32::MIN, 1, i32::MIN + 4, 5), 1.0, 1.1, Resample::PreserveDetails),
        (Rect::new(i32::MAX - 8, 1, i32::MAX - 4, 5), 1.0, 1.1, Resample::PreserveDetails),
    ];
    for format in [PixelFormat::RGBA8, PixelFormat::RGBA16, PixelFormat::RGBA32F] {
        for (area, sx, sy, filter) in cases {
            let mut source = Surface::new(format);
            source.fill_rect(area, &[0.75, 0.25, 0.5, 1.0]);
            let canvas = Rect::new(0, 0, 8, 8);
            let bound = resize_output_bounds(&source, sx, sy, filter);
            let actual = resize_surface_in_canvas(&source, sx, sy, filter, canvas);
            assert!(bound.contains_rect(&actual.content_bounds()), "{format:?}/{filter:?}/{area:?}: {bound:?} vs {:?}", actual.content_bounds());
            assert!(actual.tiles().all(|(tile, _)| !tile.rect().intersect(&bound).is_empty()));
            if filter == Resample::PreserveDetails {
                let (inputs, outputs) = noise_surface_tiles(&source, sx, sy, canvas).unwrap();
                assert!(inputs >= actual.tile_count());
                let domain = scaled_rect(source.content_bounds().union(&canvas), sx, sy);
                let candidates: std::collections::BTreeSet<TileCoord> =
                    actual.tiles().flat_map(|(tile, _)| tile.rect().inflate(1).intersect(&domain).tiles()).collect();
                assert!(outputs >= candidates.len(), "{format:?}/{area:?}: {outputs} < {}", candidates.len());
            }
        }
    }
}

#[test]
fn noise_registry_schema_exposes_its_bounds_and_default() {
    crate::install().unwrap();
    let spec = crate::commands::find("image.imageSize").unwrap();
    let schema = crate::param_schema::of(spec).unwrap();
    let noise = schema.param("noise").unwrap();
    assert_eq!(noise.range(), Some((0.0, 100.0)));
    assert_eq!(noise.default(), Some(&crate::param_schema::DefaultValue::Num(0.0)));
}

#[test]
fn positive_noise_forecast_adds_only_the_uncredited_physical_input_and_packed_reads() {
    let session = session("rgb", 8);
    let doc = &session.active().unwrap().doc;
    let original = surface(&session);
    let (source_tiles, output_tiles) = noise_surface_tiles(original, 2.0, 2.0, doc.bounds()).unwrap();
    let intermediate = resize_surface_in_canvas(original, 2.0, 2.0, Resample::PreserveDetails, doc.bounds());
    assert_eq!(intermediate.tile_count(), 1, "a 16 px resize still allocates one whole physical tile");
    let source_bytes = photocraft_raster::stored_tiles_bytes(source_tiles as u64, &original.format());
    let credit = crate::memory_gate::image_size_surface_need(doc, 16, 16)(original.tile_count(), false);
    assert_eq!(credit, crate::memory_gate::image_size_need(doc, 16, 16));
    assert!(source_bytes > credit, "the dense-canvas estimate credits only the small canvas, not a whole tile");
    let worker = photocraft_algo::resize_noise::workspace_bytes(source_tiles, output_tiles, original.format()).unwrap();
    let packed = photocraft_algo::resize_noise::packed_reload_bytes(source_tiles, original.format()).unwrap();
    #[cfg(not(target_arch = "wasm32"))]
    assert!(packed > 0);
    let peak = image_size_noise_peak(doc, 16, 16).unwrap();
    assert_eq!(peak.worker_bytes, worker, "do not change the existing worker cap");
    assert_eq!(credit + peak.forecast_extra, source_bytes + worker as u64 + packed, "do not charge the baseline credit twice");
}

#[test]
fn positive_noise_resizes_stored_variations_like_displayed_pixels() {
    let mut session = session("rgb", 8);
    let original = surface(&session).clone();
    let canvas = session.active().unwrap().doc.bounds();
    let bounds = Rect::new(0, 0, 16, 16);
    session
        .edit("synthetic variations", |doc, active| {
            let layer = doc.layer_mut(active.unwrap()).unwrap();
            layer.generative = Some(std::sync::Arc::new(photocraft_doc::Generative::new("authored checker", vec![original.clone()])));
            Ok(())
        })
        .unwrap();

    resize(&mut session, "preserveDetails", 16, Some(json!(100)));
    let state = session.active().unwrap();
    let stored = &state.doc.layer(state.active_layer.unwrap()).unwrap().generative.as_ref().unwrap().variations[0];
    let plain = resize_surface_in_canvas(&original, 2.0, 2.0, Resample::PreserveDetails, canvas);
    let remembered = stored.try_read_region(bounds).unwrap();
    assert_eq!(state.doc.size, Size::new(16, 16));
    assert_ne!(remembered, plain.try_read_region(bounds).unwrap(), "the alternate variation also receives Reduce Noise");
    assert_eq!(remembered, surface(&session).try_read_region(bounds).unwrap());
}

#[test]
fn noise_worker_failures_preserve_runtime_error_categories() {
    use photocraft_algo::resize_noise::Error;
    let allocation = photocraft_raster::AllocationError::NotEnoughMemory { bytes: 4096 };
    assert!(matches!(resize_noise_error(Error::Allocation(allocation)), EngineError::Other(message) if message.contains("not enough memory")));
    assert!(matches!(resize_noise_error(Error::Cancelled), EngineError::Cancelled));
    for error in [Error::InvalidAmount, Error::BudgetExceeded { required: 2, limit: 1 }] {
        assert!(matches!(resize_noise_error(error), EngineError::BadParams { .. }));
    }
}
