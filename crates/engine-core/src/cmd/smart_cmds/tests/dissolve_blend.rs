use super::*;
use serde_json::json;

/// Offset at half strength (#26625) adds whole orange pixels in the newly covered strip.
#[test]
fn a_dissolved_offset_keeps_the_input_and_repeats_its_speckles_after_reopening() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300, "mode": "rgb", "depth": 8, "background": "transparent"})).unwrap();
    let placed = s
        .edit("Orange rectangle", |doc, active| {
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            surface.fill_rect(Rect::new(100, 50, 300, 250), &[1.0, 128.0 / 255.0, 0.0, 1.0]);
            Ok(surface.clone())
        })
        .unwrap();
    let id = LayerId(s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap()["layer"].as_u64().unwrap());
    s.execute("filter.other.offset", json!({"horizontal": 100, "undefinedAreas": "transparent"})).unwrap();
    s.execute("layer.smartFilter.blendingOptions", json!({"index": 0, "blend": "dissolve", "opacity": 50})).unwrap();

    let doc = &s.active().unwrap().doc;
    let pixels = |surface: &Surface| {
        let mut strip = vec![[0; 4]; 300 * 200];
        surface.read_rgba8_into(Rect::new(100, 50, 400, 250), &mut strip);
        strip
    };
    let result = pixels(smart(doc, id).unwrap().cache.as_ref().unwrap());
    let orange = [255, 128, 0, 255];
    let mut painted = 0;
    for row in result.as_chunks::<300>().0 {
        assert!(row[..200].iter().all(|&p| p == orange));
        for &p in &row[200..] {
            assert!(p == orange || p == [0; 4], "partial pixel {p:?}");
            painted += usize::from(p == orange);
        }
    }
    assert!((9_000..=11_000).contains(&painted), "{painted} of 20,000 pixels painted");

    // Run the saved stack afresh, bypassing the stored appearance and the stage cache.
    let bytes = photocraft_format::save_to_bytes(doc, &Default::default()).unwrap();
    let reopened = photocraft_format::load_from_bytes(&bytes).unwrap();
    let rerendered = apply_smart_filters(&placed, smart(&reopened, id).unwrap(), reopened.bounds()).unwrap();
    assert!(pixels(&rerendered) == result);
}

#[test]
fn full_strength_dissolve_keeps_filtered_alpha_and_input_only_pixels() {
    let mut base = Surface::new(PixelFormat::RGBA32F);
    let mut filtered = Surface::new(PixelFormat::RGBA32F);
    filtered.fill_rect(Rect::new(1, 0, 3, 1), &[1.0, 0.0, 0.0, 0.25]);

    for alpha in [0.5, 1.0] {
        base.fill_rect(Rect::new(0, 0, 2, 1), &[0.0, 0.0, 1.0, alpha]);
        let result = blend_surfaces(&base, &filtered, BlendMode::Dissolve, 1.0);
        assert_eq!(result.rgba(0, 0), base.rgba(0, 0));
        assert_eq!(result.rgba(1, 0), filtered.rgba(1, 0));
        assert_eq!(result.rgba(2, 0), filtered.rgba(2, 0));
    }
}

#[test]
fn dissolve_chooses_whole_colours_at_document_positions_on_unchanged_coverage() {
    let area = Rect::new(-16, 5, 16, 6);
    let mut base = Surface::new(PixelFormat::RGBA32F);
    let mut filtered = Surface::new(PixelFormat::RGBA32F);
    let before = [0.0, 0.0, 1.0, 0.5];
    let after = [1.0, 0.0, 0.0, 0.5];
    base.fill_rect(area, &before);
    filtered.fill_rect(area, &after);
    for opacity in [0.0, 0.5, 1.0] {
        let result = blend_surfaces(&base, &filtered, BlendMode::Dissolve, opacity);
        for x in area.x0..area.x1 {
            let expected = if photocraft_color::dissolve_paints(x, area.y0, opacity) { after } else { before };
            assert_eq!(result.rgba(x, area.y0), expected);
        }
    }
}
