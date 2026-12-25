//! Synthetic documents for the Grain command's mode rules (#19669).

use super::*;
use photocraft_doc::Color;

const GRAIN: &str = "layer.newAdjustmentLayer.grain";
const BITS_32: &str = "image.mode.bits32";
const COLOR_TARGETS: [(&str, ColorMode); 3] =
    [("image.mode.grayscale", ColorMode::Grayscale), ("image.mode.cmyk", ColorMode::Cmyk), ("image.mode.lab", ColorMode::Lab)];

fn session(doc: Document) -> Session {
    let mut session = crate::session();
    session.add_document(doc, None);
    session
}

fn document(mode: ColorMode, depth: SampleType) -> Document {
    Document::with_background("Mode conversion", Size::new(24, 16), mode, depth, Color::rgb(0.2, 0.5, 0.8))
}

fn doc(session: &Session) -> &Document {
    &session.active().unwrap().doc
}

fn history_len(session: &Session) -> usize {
    session.active().unwrap().history.past_len()
}

fn grain_document(depth: SampleType) -> (Document, LayerId, LayerId, LayerId) {
    let mut session = session(document(ColorMode::Rgb, depth));
    let result = session.execute(GRAIN, json!({"amount": 80})).unwrap();
    let id = LayerId(result["layer"].as_u64().unwrap());
    let mut source = doc(&session).clone();
    let grain = source.remove(id).unwrap();
    let group = Layer::group("Grain group", vec![grain]);
    let group_id = group.id;
    let format = if depth == SampleType::U8 { PixelFormat::RGBA8 } else { PixelFormat::RGBA16 };
    let mut upper = Layer::raster("Independent foreground", format);
    upper.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 4, 4), &[0.8, 0.3, 0.3, 1.0]);
    let upper_id = upper.id;
    source.layers.push(group);
    source.layers.push(upper);
    (source, id, group_id, upper_id)
}

#[test]
fn creation_reuses_the_menu_gate() {
    for depth in [SampleType::U8, SampleType::U16] {
        let mut session = session(document(ColorMode::Rgb, depth));
        assert!(session.is_enabled(GRAIN));
        assert!(session.execute(GRAIN, json!({})).is_ok());
    }
    for (mode, depth) in
        [(ColorMode::Rgb, SampleType::F32), (ColorMode::Grayscale, SampleType::U8), (ColorMode::Cmyk, SampleType::U16), (ColorMode::Lab, SampleType::U8)]
    {
        let mut session = session(document(mode, depth));
        let before = session.active().unwrap().doc.clone();
        let reason = "Grain layers require RGB color with 8 or 16 bits per channel.";
        assert_eq!(session.disabled_reason(GRAIN).as_deref(), Some(reason), "{mode:?} {depth:?}");
        assert!(matches!(session.execute(GRAIN, json!({})), Err(EngineError::Disabled(_, why)) if why == reason));
        assert!(std::sync::Arc::ptr_eq(&before, &session.active().unwrap().doc));
        assert_eq!(history_len(&session), 0);
    }
}

#[test]
fn unmeasured_modes_follow_the_existing_adjustment_creation_rules() {
    for mode in [ColorMode::Indexed, ColorMode::Bitmap, ColorMode::Duotone, ColorMode::Multichannel] {
        let source = document(mode, SampleType::U8);
        let mut grain = session(source.clone());
        let mut ordinary = session(source);
        // Invert now has its own mode restrictions. Clarity and dehaze still uses the generic layer gate.
        let other = "layer.newAdjustmentLayer.clarityDehaze";
        assert_eq!(grain.is_enabled(GRAIN), ordinary.is_enabled(other), "{mode:?}");
        assert_eq!(grain.execute(GRAIN, json!({})).is_ok(), ordinary.execute(other, json!({})).is_ok(), "{mode:?}");
    }
}

#[test]
fn mode_commands_discard_the_grain_without_baking_it() {
    for depth in [SampleType::U8, SampleType::U16] {
        for (command, target) in COLOR_TARGETS {
            let (source, grain, group, upper) = grain_document(depth);
            let mut control = source.clone();
            control.remove(grain);
            let mut control = session(control);
            control.execute(command, json!({})).unwrap();

            let mut session = session(source);
            session.select_layer(grain).unwrap();
            let before = history_len(&session);
            session.execute(command, json!({})).unwrap();
            assert_eq!(doc(&session).mode, target);
            assert!(doc(&session).layer(grain).is_none(), "{command} {depth:?}");
            assert!(doc(&session).layer(group).is_some() && doc(&session).layer(upper).is_some());
            assert_eq!(photocraft_compose::flatten(doc(&session)).px, photocraft_compose::flatten(doc(&control)).px);
            assert_eq!(history_len(&session), before + 1);
            assert_eq!(session.active().unwrap().active_layer, Some(group));
            session.execute("edit.undo", json!({})).unwrap();
            assert_eq!(doc(&session).mode, ColorMode::Rgb);
            assert_eq!(session.active().unwrap().active_layer, Some(grain));
        }
    }
}

#[test]
fn existing_grain_cannot_leak_into_an_unsupported_color_mode() {
    let (rgb, grain, _, _) = grain_document(SampleType::U8);
    // Simulate a document saved with Grain in a mode that now rejects creation, and one
    // where creation remains on the ordinary adjustment-layer route.
    for mode in [ColorMode::Cmyk, ColorMode::Indexed] {
        let mut source = document(mode, SampleType::U8);
        source.layers.push(rgb.layer(grain).unwrap().clone());
        let mut session = session(source);
        session.execute("image.mode.grayscale", json!({})).unwrap();
        assert_eq!(doc(&session).mode, ColorMode::Grayscale);
        assert!(doc(&session).layer(grain).is_none(), "{mode:?}");
        session.execute("edit.undo", json!({})).unwrap();
        assert_eq!(doc(&session).mode, mode);
        assert!(doc(&session).layer(grain).is_some());
    }
}

#[test]
fn float_conversion_bakes_grain_before_widening() {
    for depth in [SampleType::U8, SampleType::U16] {
        let (source, grain, _, upper) = grain_document(depth);
        let encoded = &photocraft_compose::flatten(&source).px;
        let mut without = source.clone();
        without.remove(grain);
        assert_ne!(encoded, &photocraft_compose::flatten(&without).px);

        let mut session = session(source);
        session.select_layer(upper).unwrap();
        let before = history_len(&session);
        session.execute(BITS_32, json!({})).unwrap();
        assert_eq!(doc(&session).depth, SampleType::F32);
        assert!(doc(&session).layer(grain).is_none());
        assert!(doc(&session).layer(upper).is_some());
        assert_eq!(session.active().unwrap().active_layer, Some(upper));
        assert_eq!(history_len(&session), before + 1);
        let linear = &photocraft_compose::flatten(doc(&session)).px;
        let transfer = photocraft_compose::adjust::Transfer::for_document(ColorMode::Rgb, depth);
        for (before, after) in encoded.iter().zip(linear) {
            for channel in 0..3 {
                assert!((before[channel] - transfer.encode(after[channel])).abs() < 0.0001, "{depth:?}: {before:?} vs {after:?}");
            }
            assert_eq!(before[3], after[3]);
        }
        session.execute("edit.undo", json!({})).unwrap();
        assert!(doc(&session).layer(grain).is_some());
        assert_eq!(doc(&session).depth, depth);
    }
}
